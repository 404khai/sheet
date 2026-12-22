// Audit one local codex exec --json turn. IDs and action names are used only
// to pair events in memory. Never copy event objects or error text into reports.
import { codexProfile } from './codex-profile.mjs';
import { isMcpApprovalError } from './codex-diagnostics.mjs';

const fields = ['input_tokens', 'cached_input_tokens', 'output_tokens'];
export function validCodexUsage(usage) {
  return (
    fields.every((key) => Number.isSafeInteger(usage?.[key]) && usage[key] >= 0) &&
    usage.cached_input_tokens <= usage.input_tokens &&
    Number.isSafeInteger(usage.input_tokens + usage.output_tokens) &&
    usage.input_tokens + usage.output_tokens > 0
  );
}

export const isCodexEnd = (event) => ['turn.completed', 'turn.failed'].includes(event?.type);
const nonempty = (text) => typeof text === 'string' && text.trim().length > 0;

export function createCodexMeter(server = 'sheet') {
  const failures = new Set();
  const fail = (reason) => failures.add(reason);
  const open = new Map();
  const closed = new Set();
  const toolErrors = new Set();
  const unexpectedItems = new Map();
  const unexpectedToolCallShapes = new Map();
  let execWrappers = 0;
  let usageDetails;
  let stage = 'initial',
    lastTime = 0,
    seconds = null,
    usage = null,
    tokens = null,
    observedModel = null,
    observedEffort = null,
    denials = 0,
    matchingTool = false,
    done = false;

  function checkSettings(data) {
    if (!data || typeof data !== 'object') return;
    for (const key of ['provider', 'model_provider', 'modelProvider']) {
      if (Object.hasOwn(data, key) && data[key] !== codexProfile.provider)
        fail('Unexpected Codex provider.');
    }
    if (Object.hasOwn(data, 'model')) {
      if (data.model === codexProfile.model) observedModel = codexProfile.model;
      else fail('Unexpected Codex model.');
    }
    for (const key of ['effort', 'reasoning_effort', 'model_reasoning_effort', 'reasoningEffort']) {
      if (!Object.hasOwn(data, key)) continue;
      if (data[key] === codexProfile.effort) observedEffort = codexProfile.effort;
      else fail('Unexpected Codex reasoning effort.');
    }
  }

  function checkErrors(event) {
    const item = event.item;
    const approvalBlocked = isMcpApprovalError(event);
    const signals = [event, item, item?.result, item?.result?.structured_content];
    if (
      approvalBlocked ||
      signals.some(
        (d) =>
          d?.permission_denied ||
          d?.permission_denials?.length ||
          ['denied', 'declined', 'blocked', 'permission_denied'].includes(d?.status) ||
          d?.subtype === 'permission_denied',
      )
    ) {
      denials++;
      fail(
        approvalBlocked
          ? 'Codex could not obtain approval for an MCP tool call.'
          : 'A tool permission was denied.',
      );
    }
    if (
      signals.some(
        (d) =>
          d?.error ||
          d?.errors?.length ||
          d?.isError ||
          d?.is_error ||
          d?.success === false ||
          ['failed', 'error', 'interrupted', 'cancelled'].includes(d?.status),
      ) ||
      (item?.type === 'command_execution' && item.exit_code != null && item.exit_code !== 0)
    ) {
      if (item) toolErrors.add(item.id);
      fail(item ? 'A tool returned an error.' : 'Codex reported an error.');
    }
  }

  function checkItem({ type, item }) {
    if (!nonempty(item?.id)) return fail('Missing Codex item ID.');
    const started = type === 'item.started',
      complete = type === 'item.completed';
    const prior = open.get(item.id);
    if (closed.has(item.id) || (started && prior) || (!started && !complete && !prior))
      fail('Invalid Codex item ordering.');

    let action = item.type;
    const mcp = item.type === 'mcp_tool_call';
    const wrapperExtras =
      item.type === 'tool_call'
        ? Object.keys(item).filter((key) => !['id', 'type', 'tool'].includes(key))
        : null;
    // Codex CLI 0.179.0 emits statusless pairs around its tool dispatcher.
    // Discovery can have no visible child. The wrapper never supplies proof
    // of design-tool activity, and child items still pass all checks below.
    if (
      item.type === 'tool_call' &&
      item.tool === 'exec' &&
      (started || complete) &&
      wrapperExtras.length === 0
    ) {
      action = 'tool_call:' + item.tool;
      if (done) fail('Tool activity after the final reply.');
      if (complete && prior !== action) fail('Missing tool start.');
      else if (complete) execWrappers++;
    } else if (mcp) {
      if (done) fail('Tool activity after the final reply.');
      if (item.status !== (complete ? 'completed' : 'in_progress')) fail('Unexpected tool status.');
      if (!nonempty(server) || item.server !== server || !nonempty(item.tool))
        fail('Unexpected tool or MCP server.');
      else if (complete) matchingTool = true;
      if (nonempty(item.tool)) action = item.type + ':' + item.tool;
      if (complete && !prior) fail('Missing tool start.');
    } else if (['command_execution', 'file_change', 'view_image', 'image_view'].includes(item.type)) {
      fail('Unexpected native tool.');
    } else if (item.type === 'agent_message') {
      if (complete) {
        if (done) fail('More output after the final reply.');
        done =
          nonempty(item.text) &&
          /^done\.?$/i.test(item.text.trim()) &&
          (item.phase == null || item.phase === 'final_answer');
      }
    } else if (item.type !== 'reasoning' && item.type !== 'todo_list') {
      // Only fixed categories may reach a saved measurement. Item names,
      // arguments, results and IDs can contain private workspace material.
      const category = ['tool_call', 'web_search', 'collab_tool_call', 'error'].includes(item.type)
        ? item.type
        : 'other';
      unexpectedItems.set(category, (unexpectedItems.get(category) ?? 0) + 1);
      if (category === 'tool_call') {
        // A pair of rejected events alone cannot tell us why a wrapper failed.
        // Count only fixed labels. Never save unknown tool or field names.
        const phase = started ? 'started' : complete ? 'completed' : 'updated';
        const tool = ['exec', 'view_image', 'image_view', 'apply_patch'].includes(item.tool)
          ? item.tool
          : nonempty(item.tool)
            ? 'other'
            : 'missing';
        const shape = !wrapperExtras.length
          ? 'bare'
          : wrapperExtras.length === 1 && wrapperExtras[0] === 'status'
            ? 'status_only'
            : 'extra_fields';
        const key = [phase, tool, shape].join(':');
        unexpectedToolCallShapes.set(key, (unexpectedToolCallShapes.get(key) ?? 0) + 1);
      }
      fail('Unexpected Codex item.');
    }

    if (prior && prior !== action) fail('Codex item changed during execution.');
    if (complete) {
      open.delete(item.id);
      closed.add(item.id);
    } else if (started) open.set(item.id, action);
  }

  function push(event, time) {
    if (!Number.isFinite(time) || time < lastTime) {
      fail('Invalid clock ordering.');
      return tokens ?? 0;
    }
    lastTime = time;
    if (stage === 'ended') {
      fail('More events after the turn ended.');
      return tokens ?? 0;
    }
    if (!nonempty(event?.type)) {
      fail('Invalid Codex stream event.');
      return 0;
    }
    checkSettings(event);
    checkSettings(event.metadata);
    checkSettings(event.reasoning);
    checkSettings(event.item);
    checkErrors(event);
    if (event.type === 'thread.started') {
      if (stage !== 'initial' || !nonempty(event.thread_id)) fail('Invalid Codex thread start.');
      stage = 'thread';
    } else if (event.type === 'turn.started') {
      if (stage !== 'thread') fail('Expected exactly one Codex turn.');
      stage = 'turn';
    } else if (isCodexEnd(event)) {
      if (stage !== 'turn' || open.size) fail('Incomplete Codex turn.');
      stage = 'ended';
      seconds = time;
      if (time <= 0) fail('Invalid result time.');
      if (event.type === 'turn.failed') fail('Codex turn failed.');
      else if (!validCodexUsage(event.usage)) fail('Incomplete final token usage.');
      else {
        usage = Object.fromEntries(fields.map((key) => [key, event.usage[key]]));
        // Optional subdivisions never change the three-field usage contract
        // or enter the total a second time.
        for (const [key, limit] of [
          ['cache_write_input_tokens', usage.input_tokens],
          ['reasoning_output_tokens', usage.output_tokens],
        ]) {
          const count = event.usage[key];
          if (Number.isSafeInteger(count) && count >= 0 && count <= limit)
            (usageDetails ??= {})[key] = count;
        }
        // Cached tokens are already included in input_tokens.
        tokens = usage.input_tokens + usage.output_tokens;
      }
    } else if (['item.started', 'item.updated', 'item.completed'].includes(event.type)) {
      if (stage !== 'turn') fail('Codex item outside a turn.');
      checkItem(event);
    } else {
      fail(event.type === 'error' ? 'Codex reported an error.' : 'Unexpected Codex event.');
    }
    return tokens ?? 0;
  }

  function finish(code) {
    if (code !== 0) fail('Process did not exit successfully.');
    if (stage !== 'ended') fail('No final result.');
    if (!matchingTool) fail('No matching tool activity.');
    if (!done) fail('Missing successful Done response.');
    return {
      status: failures.size ? 'excluded' : 'pending_review',
      reasons: [...failures],
      observed_model: observedModel,
      observed_effort: observedEffort,
      tool_errors: toolErrors.size,
      permission_denial_events: denials,
      ...(execWrappers ? { exec_wrapper_pairs: execWrappers } : {}),
      ...(unexpectedItems.size ? { unexpected_item_events: Object.fromEntries(unexpectedItems) } : {}),
      ...(unexpectedToolCallShapes.size
        ? { unexpected_tool_call_shapes: Object.fromEntries(unexpectedToolCallShapes) }
        : {}),
      // exec has no separate retry event. Stream errors exclude the attempt.
      // This CLI event stream has no reliable count of transport retries.
      seconds,
      tokens,
      usage,
      ...(usageDetails ? { usage_details: usageDetails } : {}),
      events: [],
    };
  }
  return { push, finish };
}
