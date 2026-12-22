import test from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Readable } from 'node:stream';
import { attempts, createAttempt, save } from '../scripts/attempts.mjs';
import { createCodexMeter, validCodexUsage } from '../scripts/codex-meter.mjs';
import { measure } from '../scripts/measure.mjs';
import { profileFor, profiles } from '../scripts/profiles.mjs';
import { binary, brief, digest, makeArgs, templateHash } from '../scripts/protocol.mjs';
import { recordAttempt } from '../scripts/record.mjs';
import { checks, evaluate } from '../scripts/review.mjs';
import { summarize } from '../scripts/summary.mjs';

const counts = { input_tokens: 25, cached_input_tokens: 20, output_tokens: 15 };
const thread = { type: 'thread.started', thread_id: 'PRIVATE-thread' };
const start = { type: 'turn.started' };
const call = { id: 'PRIVATE-call', type: 'mcp_tool_call', server: 'sheet', tool: 'writeHtml', arguments: 'PRIVATE' };
const begin = { type: 'item.started', item: { ...call, status: 'in_progress' } };
const result = { type: 'item.completed', item: { ...call, status: 'completed', error: null } };
const done = { type: 'item.completed', item: { id: 'PRIVATE-message', type: 'agent_message', text: 'Done' } };
const end = { type: 'turn.completed', usage: { ...counts, reasoning_output_tokens: 7 } };
const success = [thread, start, begin, result, done, end];
const trace =
  '2026-12-22T10:11:12.000Z  INFO codex_otel.trace_safe: event.name="codex.conversation_starts" ' +
  'conversation.id="PRIVATE-thread" originator=codex_exec provider_name="OpenAI" auth_mode=Chatgpt ' +
  'model="gpt-6.3-astra" reasoning_effort=high\n';

function meterReport(events, code = 0) {
  const meter = createCodexMeter();
  events.forEach((event, i) => meter.push(event, (i + 1) / 4));
  const report = meter.finish(code);
  assert.ok(!JSON.stringify(report).includes('PRIVATE'));
  return report;
}

test('each profile keeps the brief and changes only the agent', () => {
  for (const profile of Object.values(profiles)) {
    const args = makeArgs('/tmp/attempt', profile);
    assert.equal(args.at(-1), brief);
    assert.equal(args[args.indexOf('--model') + 1], profile.model);
    assert.equal(templateHash(profile), templateHash(profile));
  }
  assert.equal(new Set(Object.values(profiles).map(templateHash)).size, Object.keys(profiles).length);
  const args = makeArgs('/tmp/attempt', profiles.astra);
  for (const value of [
    'model_reasoning_effort="high"',
    'features.shell_tool=false',
    'mcp_servers.sheet.command=' + JSON.stringify(binary),
    'mcp_servers.sheet.env.SHEET_DATA_DIR="/tmp/attempt/sheet"',
  ])
    assert.ok(args.includes(value), value);
  assert.throws(() => profileFor('other'));
});

test('Codex totals count cached input once and reject failures', () => {
  const report = meterReport(success);
  assert.equal(report.status, 'pending_review');
  assert.equal(report.tokens, 40);
  assert.deepEqual(report.usage, counts);
  assert.deepEqual(report.usage_details, { reasoning_output_tokens: 7 });
  assert.equal(validCodexUsage({ ...counts, cached_input_tokens: 26 }), false);
  const native = { type: 'item.completed', item: { id: 'x', type: 'command_execution', status: 'completed', exit_code: 0 } };
  for (const events of [
    success.slice(0, -1),
    [thread, start, done, end],
    [thread, start, begin, result, end],
    [thread, start, begin, result, native, done, end],
    [thread, start, begin, { ...result, item: { ...result.item, status: 'failed' } }, done, end],
    [thread, start, { ...begin, item: { ...begin.item, server: 'other' } }, done, end],
  ])
    assert.equal(meterReport(events).status, 'excluded');
  assert.equal(meterReport(success, 1).status, 'excluded');
});

test('a Codex attempt needs a matching runtime profile and never pools with Claude', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'codex-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const simulate = (log) => {
    const dir = createAttempt(root);
    let edited = false;
    return recordAttempt({ dir, cwd: dir, id: 'x', binaryHash: digest('mock'), profile: profiles.astra, version: '1.2.3' }, {
      countdown: 0,
      inspect: () => (edited ? { revision: 1, roots: 1 } : { revision: 0, roots: 0 }),
      run: (args, cwd, options) => measure(args, cwd, {
        ...options,
        display: false,
        launch(command) {
          assert.equal(command, 'codex');
          edited = true;
          const child = new EventEmitter();
          child.exitCode = 0;
          child.stderr = new EventEmitter();
          child.stdout = Readable.from(success.map((event) => JSON.stringify(event) + '\n'));
          setImmediate(() => {
            child.stderr.emit('data', Buffer.from(log));
            child.emit('close', 0);
          });
          return child;
        },
      }),
    });
  };
  const report = await simulate(trace);
  assert.equal(report.status, 'pending_review');
  assert.equal(report.observed_effort, 'high');
  assert.deepEqual(report.tool_calls.map(([, name]) => name), ['writeHtml']);
  assert.equal((await simulate('')).status, 'excluded');
  assert.equal((await simulate(trace.replace('=high', '=low'))).status, 'excluded');
  const [row] = attempts(root);
  save(join(row.dir, 'review.json'), evaluate(row, checks.map(() => true), [false, false, false, false]));
  const rows = attempts(root);
  assert.equal(summarize(rows).median_tokens, 40);
  assert.throws(
    () => summarize([...rows, { ...row, config: { ...row.config, protocol: 'signal-v2-sheet' } }]),
    /Different agents/,
  );
});
