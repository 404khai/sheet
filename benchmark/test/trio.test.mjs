import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { read } from '../scripts/attempts.mjs';
import { profiles } from '../scripts/profiles.mjs';
import { brief, makeArgs } from '../scripts/protocol.mjs';
import { attempt, prompts, runSeries } from '../scripts/trio.mjs';

test('each design has a fresh target and the same isolated Codex profile as Signal', async () => {
  assert.deepEqual(Object.keys(prompts), ['Signal', 'Ledger', 'Meridian']);
  assert.equal(prompts.Signal, brief);
  for (const [name, prompt] of Object.entries(prompts)) {
    const dir = '/test/' + name;
    let edited = false;
    const report = await attempt(dir, '/scratch', name, {
      prepare(path, _, title) {
        assert.equal(path, dir);
        assert.equal(title, name);
        return 'original';
      },
      inspect(path, id) {
        assert.equal(path, dir);
        assert.equal(id, 'original');
        return edited ? { revision: 1, roots: 1 } : { revision: 0, roots: 0 };
      },
      async run(args, cwd, { profile, onTool }) {
        assert.equal(cwd, '/scratch');
        assert.equal(profile, profiles.astra);
        assert.deepEqual(args, [...makeArgs(dir, profile).slice(0, -1), prompt]);
        onTool({ arguments: { html: 'PRIVATE' }, result: { content: [
          { type: 'text', text: '€' }, { type: 'image', data: 'PRIVATE' },
        ] } });
        edited = true;
        return { report: { status: 'pending_review', reasons: [], tokens: 123 } };
      },
    });
    assert.equal(report.status, 'pending_review');
    assert.equal(report.tokens, 123);
    assert.deepEqual(report.responses, [{ argument_bytes: 18, text_bytes: 3, images: 1 }]);
    assert.ok(!JSON.stringify(report).includes('PRIVATE'));
  }
});

test('failed attempts and extra frames cannot qualify for a comparison', async () => {
  for (const [roots, hasImage, reasons] of [[0, true, []], [1, false, []], [1, true, ['Error']], [2, true, []]]) {
    let checked = false;
    const report = await attempt('/test', '/scratch', 'Ledger', {
      prepare: () => 'original',
      inspect() {
        if (checked) return { revision: 1, roots };
        checked = true;
        return { revision: 0, roots: 0 };
      },
      async run(args, cwd, { onTool }) {
        if (hasImage) onTool({ result: { content: [{ type: 'image' }] } });
        return { report: { status: 'pending_review', reasons } };
      },
    });
    assert.equal(report.status, 'excluded');
  }
  await assert.rejects(attempt('/test', '/scratch', 'Other'), /Unknown brief/);
});

test('the series saves usage on Ctrl-C and never starts another paid attempt', async (t) => {
  t.mock.method(console, 'log', () => {});
  for (const [interrupted, tokens] of [[true, 40], [true, null], [false, 40]]) {
    const root = mkdtempSync(join(tmpdir(), 'trio-test-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const started = [];
    const reasons = ['A tool returned an error.'];
    if (interrupted) reasons.push('Interrupted by operator.');
    const report = { status: 'excluded', reasons, seconds: 1, tokens, tool_calls: [], tool_errors: 1 };
    const code = await runSeries(root, {
      build: () => 'same', hash: 'same',
      async run(dir, cwd, name) {
        started.push({ dir, cwd, name });
        return report;
      },
    });
    assert.equal(code, interrupted ? 130 : 0);
    assert.deepEqual(started.map((s) => s.name), interrupted ? ['Signal'] : Object.keys(prompts));
    for (const { dir, cwd } of started) {
      assert.deepEqual(read(join(dir, 'measurement.json')), report);
      assert.equal(existsSync(cwd), false);
    }
  }
});

test('a failed post-run binary check preserves the report before stopping', async (t) => {
  t.mock.method(console, 'log', () => {});
  for (const interrupted of [false, true]) {
    const root = mkdtempSync(join(tmpdir(), 'trio-build-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    let checks = 0, file;
    const code = await runSeries(root, {
      hash: 'same',
      build() {
        if (++checks === 2) throw Error('ENOENT: private binary path');
        return 'same';
      },
      async run(dir, cwd, name) {
        assert.equal(name, 'Signal');
        file = join(dir, 'measurement.json');
        return {
          status: interrupted ? 'excluded' : 'pending_review',
          reasons: interrupted ? ['Interrupted by operator.'] : [],
          seconds: 1, tokens: 40, tool_calls: [], tool_errors: 0,
        };
      },
    });
    assert.equal(checks, 2);
    assert.equal(code, interrupted ? 130 : 1);
    const saved = read(file);
    assert.equal(saved.status, 'excluded');
    assert.equal(saved.tokens, 40);
    assert.equal(saved.reasons.includes('Interrupted by operator.'), interrupted);
    assert.equal(saved.reasons.at(-1), 'Could not verify the Sheet executable after the attempt.');
    assert.ok(!JSON.stringify(saved).includes('private binary path'));
  }
});
