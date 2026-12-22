// One fresh main-agent stream per attempt. Persist only allowlisted numbers,
// categories and fixed messages. Never store raw prompts from tools or chat.
import { defaultProfile } from './profiles.mjs';
import { streamAudit } from './stream-audit.mjs';

export const fields = [
  'input_tokens',
  'output_tokens',
  'cache_creation_input_tokens',
  'cache_read_input_tokens',
];
export const total = (usage) => fields.reduce((sum, key) => sum + usage[key], 0);

function usageOf(raw) {
  if (!fields.every((key) => Number.isSafeInteger(raw?.[key]) && raw[key] >= 0)) return null;
  if (!Number.isSafeInteger(total(raw))) return null;
  return Object.fromEntries(fields.map((key) => [key, raw[key]]));
}

export function createMeter(profile = defaultProfile) {
  const { model } = profile;
  const messages = new Map();
  const snapshots = [];
  const failures = new Set();
  const fail = (reason) => failures.add(reason);
  const audit = streamAudit(fail, profile);
  let observedModel = null,
    result = null;
  let lastTime = 0,
    live = 0,
    matchingTool = false,
    finalSeen = false;
  let consistent = true;
  const snapshotTotals = Object.fromEntries(fields.map((key) => [key, 0]));

  function checkTool({ name }) {
    if (name === 'Agent' || name === 'Task') return fail('Subagent used.');
    if (!audit.permits(name)) return fail('Unexpected tool or MCP server.');
    matchingTool = true;
  }

  function assistant(message, time) {
    if (message?.model !== model) fail('Missing or different model on an assistant response.');
    else observedModel = model;
    for (const block of Array.isArray(message?.content) ? message.content : [])
      if (block?.type === 'tool_use') checkTool(block);
    const usage = usageOf(message?.usage);
    if (!usage || typeof message?.id !== 'string' || !message.id.trim())
      return fail('Missing assistant ID or incomplete usage.');
    // Multiple events can describe the same message. Replace its old snapshot.
    const previous = messages.get(message.id);
    for (const key of fields) snapshotTotals[key] += usage[key] - (previous?.[key] ?? 0);
    messages.set(message.id, usage);
    const current = total(snapshotTotals);
    if (!Number.isSafeInteger(current) || current < live) consistent = false;
    if (current > live) {
      if (snapshots.at(-1)?.[0] === time) snapshots.pop();
      snapshots.push([time, current]);
    }
    live = current;
  }

  function push(event, time) {
    if (!Number.isFinite(time) || time < lastTime) {
      fail('Invalid clock ordering.');
      return live;
    }
    lastTime = time;
    if (typeof event?.type !== 'string') {
      fail('Invalid stream event.');
      return live;
    }
    audit.observe(event);
    if (event.parent_tool_use_id) fail('Subagent used.');
    if (event.type === 'stream_event') fail('Partial stream received.');
    if (event.type === 'assistant') {
      if (finalSeen) fail('Assistant output after result.');
      else assistant(event.message, time);
    }
    if (event.type === 'result') {
      if (finalSeen) {
        fail('More than one result.');
        return live;
      }
      finalSeen = true;
      if (
        event.subtype !== 'success' ||
        typeof event.result !== 'string' ||
        !/^done\.?$/i.test(event.result.trim())
      )
        fail('Missing successful Done response.');
      const usage = usageOf(event.usage);
      if (!usage || total(usage) === 0) fail('Incomplete final token usage.');
      if (time <= 0) fail('Invalid result time.');
      result = { seconds: time, tokens: usage ? total(usage) : null, usage };
      if (usage && fields.some((key) => snapshotTotals[key] > usage[key])) consistent = false;
    }
    return result?.tokens ?? live;
  }

  function finish(code) {
    if (code !== 0) fail('Process did not exit successfully.');
    if (!finalSeen) fail('No final result.');
    if (!observedModel) fail('No matching assistant model.');
    if (!matchingTool) fail('No matching tool activity.');
    return {
      status: failures.size ? 'excluded' : 'pending_review',
      reasons: [...failures],
      observed_model: observedModel,
      ...audit.report(),
      seconds: result?.seconds ?? null,
      tokens: result?.tokens ?? null,
      usage: result?.usage ?? null,
      events: consistent ? snapshots.filter(([t]) => !result || t < result.seconds) : [],
    };
  }
  return { push, finish };
}
