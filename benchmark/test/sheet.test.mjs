import test from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Readable } from 'node:stream';
import { attempts, createAttempt, save, settings } from '../scripts/attempts.mjs';
import { checkLogin, launchEnvironment, measure } from '../scripts/measure.mjs';
import { binary, brief, digest, historicalInstructions, makeArgs, model, templateHash } from '../scripts/protocol.mjs';
import { recordAttempt } from '../scripts/record.mjs';
import { checks, evaluate } from '../scripts/review.mjs';
import { callSheet, inspectSheet, prepareSheet } from '../scripts/sheet.mjs';
import { series, summarize } from '../scripts/summary.mjs';

const hash = digest('mock build');
function temporary(t) {
  const dir = mkdtempSync(join(tmpdir(), 'signal-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test('one unchanged brief, one Sheet connection, no built-ins or shell overrides', (t) => {
  const dir = temporary(t);
  const args = makeArgs(dir);
  const flag = (name) => args[args.indexOf(name) + 1];
  assert.equal(args.at(-1), brief);
  assert.equal(flag('--model'), 'claude-opus-5-5');
  assert.equal(flag('--effort'), 'medium');
  assert.equal(flag('--tools'), '');
  assert.equal(flag('--allowedTools'), 'mcp__sheet');
  assert.equal(flag('--permission-mode'), 'dontAsk');
  assert.match(flag('--append-system-prompt'), /context tool with op: "listDesigns"/);
  assert.ok(args.includes('--strict-mcp-config'));
  assert.deepEqual(JSON.parse(flag('--mcp-config')).mcpServers, {
    sheet: { type: 'stdio', command: binary, args: ['--stdio'], env: { SHEET_DATA_DIR: join(dir, 'sheet') } },
  });
  assert.deepEqual(
    launchEnvironment({ HOME: 'home', USER: 'tester', SHEET_DATA_DIR: 'private', ANTHROPIC_API_KEY: 'private' }),
    { HOME: 'home', USER: 'tester' },
  );
  assert.throws(() => settings(dir, [...args, '--model', 'other'], false, hash));
  assert.throws(() => settings(dir, makeArgs(join(dir, 'other')), false, hash));
});

test('login check uses the runner environment and rejects missing or unreadable status', (t) => {
  const cwd = temporary(t);
  checkLogin(cwd, (command, args, options) => {
    assert.equal(command, 'claude');
    assert.deepEqual(args, ['--setting-sources', 'project', 'auth', 'status', '--json']);
    assert.deepEqual(options.env, launchEnvironment());
    assert.equal(options.cwd, cwd);
    return { status: 0, stdout: '{"loggedIn":true}' };
  });
  assert.throws(
    () => checkLogin(cwd, () => ({ status: 1, stdout: '{"loggedIn":false}' })),
    /claude auth login/,
  );
  for (const stdout of ['PRIVATE', '{}', '{"loggedIn":"true"}']) {
    assert.throws(
      () => checkLogin(cwd, () => ({ status: 0, stdout })),
      (error) => error.message.includes('No attempt started') && !error.message.includes('PRIVATE'),
    );
  }
});

test('setup and inspection address only a fresh catalog and its original design', (t) => {
  const dir = temporary(t);
  const execute = (command, args, { input, env }) => {
    assert.equal(command, binary);
    assert.deepEqual(args, ['--stdio']);
    assert.equal(env.SHEET_DATA_DIR, join(dir, 'sheet'));
    const requests = input.trim().split('\n').map((line) => JSON.parse(line));
    assert.deepEqual(requests.map((r) => r.method), ['initialize', 'notifications/initialized', 'tools/call']);
    const { name, arguments: params } = requests[2].params;
    const calls = {
      design: [{ op: 'createDesign', name: 'Signal' }, { id: 'original', revision: 0 }],
      context: [{ op: 'listDesigns' }, [{ id: 'original' }]],
      inspect: [
        { op: 'getWebDocument', designId: 'original' },
        { designId: 'original', revision: 0, document: { roots: [] } },
      ],
    };
    assert.ok(Object.hasOwn(calls, name), 'Expected a published MCP group');
    const [expected, data] = calls[name];
    assert.deepEqual(params, expected);
    return [
      { id: 1, result: { serverInfo: { name: 'sheet-dev' } } },
      { id: 2, result: { isError: false, content: [{ type: 'text', text: JSON.stringify(data) }] } },
    ].map((r) => JSON.stringify(r)).join('\n');
  };
  const call = (path, name, args) => callSheet(path, name, args, execute);
  const id = prepareSheet(dir, call);
  assert.deepEqual(inspectSheet(dir, id, call), { revision: 0, roots: 0 });
  assert.throws(() => prepareSheet(dir, call), /EEXIST/);
  assert.throws(() => inspectSheet(dir, 'replacement', call), /original/);
  assert.throws(() => inspectSheet(dir, id, () => [{ id }, { id: 'extra' }]), /original/);
});

const usage = { input_tokens: 2, output_tokens: 4, cache_creation_input_tokens: 8, cache_read_input_tokens: 16 };
const action = (name, input = 'PRIVATE') => ({
  type: 'assistant',
  message: { id: 'step', model, usage, content: [{ type: 'tool_use', name, input }] },
});
const edit = action('mcp__sheet__writeHtml');
const done = { type: 'result', subtype: 'success', result: 'Done.', usage: { ...usage, output_tokens: 8 } };

// No processes, account, recording, real clock or persistent runs directory.
function simulate(root, events, after = { revision: 1, roots: 1 }) {
  const dir = createAttempt(root);
  let edited = false;
  let clock = 0;
  return recordAttempt({ dir, cwd: dir, id: 'original', binaryHash: hash }, {
    countdown: 0,
    inspect: () => edited ? after : { revision: 0, roots: 0 },
    run: (args, cwd) => measure(args, cwd, {
      display: false,
      now: () => clock += 250,
      launch() {
        edited = true;
        const child = new EventEmitter();
        child.exitCode = 0;
        child.stdout = Readable.from(events.map((event) => JSON.stringify(event) + '\n'));
        setImmediate(() => child.emit('close', 0));
        return child;
      },
    }),
  });
}

test('selecting a series includes failures from the same build and capture mode', async (t) => {
  const root = temporary(t);
  await simulate(root, [edit, done]);
  await simulate(root, [edit]);
  const rows = attempts(root);
  const [sample] = rows;
  const other = [
    ...rows,
    { ...sample, id:'older', config: { ...sample.config, sheet_mcp_sha256:digest('old') } },
    { ...sample, id:'region', config: { ...sample.config, video:true } },
    { ...sample, id:'window', config: { ...sample.config, video:true, capture_method:'external_window' } },
  ];
  assert.deepEqual(series(other, sample.id), rows);
  assert.equal(summarize(series(other, sample.id)).excluded, 1);
  assert.deepEqual(series(other, 'window').map((r) => r.id), ['window']);
  assert.throws(() => summarize(other), /capture settings/);
  assert.throws(() => series(other, 'missing'), /No recorded/);
});

test('saved settings with the original prompt still summarize as a separate series', (t) => {
  const dir = temporary(t);
  const config = settings(dir, makeArgs(dir), false, hash);
  const current = { id: 'current', config, status: 'interrupted' };
  const historical = {
    ...current,
    id: 'historical',
    config: {
      ...config,
      instructions_sha256: digest(historicalInstructions),
      launch_template_sha256: templateHash(undefined, historicalInstructions),
    },
  };
  assert.equal(summarize([historical]).interrupted, 1);
  assert.deepEqual(series([current, historical], current.id), [current]);
  assert.throws(() => summarize([current, historical]), /Different benchmark instructions/);
  assert.throws(() => summarize([{
    ...historical, config: { ...historical.config, launch_template_sha256: templateHash() },
  }]), /Incompatible benchmark settings/);
});

test('only reviewed edits count, using the final four usage fields once', async (t) => {
  const root = temporary(t);
  const report = await simulate(root, [edit, edit, done]);
  assert.equal(report.status, 'pending_review');
  assert.equal(report.seconds, 0.75);
  assert.equal(report.tokens, 34);
  assert.deepEqual(report.events, [[0.25, 30]]);
  assert.ok(!JSON.stringify(report).includes('PRIVATE'));
  const [row] = attempts(root);
  assert.equal(summarize([row]).median_tokens, null);
  const yes = checks.map(() => true);
  assert.equal(evaluate(row, yes, [false, false, true, false]).accepted, false);
  const review = evaluate(row, yes, [false, false, false, false]);
  save(join(row.dir, 'review.json'), review);
  const rows = attempts(root);
  assert.equal(summarize(rows).median_tokens, 34);
  rows[0].report.seconds = 1;
  assert.throws(() => summarize(rows), /review/);
});

test('foreign tools, denials, failed calls, missing usage and unchanged canvases are excluded', async (t) => {
  const root = temporary(t);
  for (const events of [
    [edit, action('mcp__other__draw'), done],
    [edit, action('Bash'), done],
    [edit, { type: 'system', subtype: 'init', mcp_servers: [{ name: 'other', status: 'connected' }] }, done],
    [edit, { ...done, permission_denials: [{}] }],
    [edit, { type: 'user', tool_use_result: { isError: true } }, done],
    [edit, { ...done, usage: { input_tokens: 1 } }],
    [edit, { ...done, result: 'Almost' }],
    [edit],
  ]) assert.equal((await simulate(root, events)).status, 'excluded');
  await simulate(root, [action('mcp__sheet__context', { op: 'listDesigns' }), done], { revision: 0, roots: 0 });
  const summary = summarize(attempts(root));
  assert.equal(summary.excluded, 9);
  assert.equal(summary.median_seconds, null);
});
