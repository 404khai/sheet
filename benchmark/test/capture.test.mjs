import test from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { alignCapture, parseRegion, startCapture, windowCapture } from '../scripts/capture.mjs';

test('silent window movies cover the full measurement and never overwrite evidence', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'window-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const source = join(root, 'raw.mp4');
  writeFileSync(source, 'sample');
  utimesSync(source, 110, 110);
  const ui = { question: async () => source };
  const opts = { origin: 100000, probe: () => 8 };
  const capture = windowCapture(join(root, 'canvas.mov'), ui, opts);
  const result = await capture.stop(4000, 9000);
  assert.equal(result.start, 2);
  assert.equal(result.coverage.status, 'estimated_complete');
  assert.equal(readFileSync(join(root, result.file), 'utf8'), 'sample');
  await assert.rejects(capture.stop(4000, 9000), /EEXIST/);
  const short = windowCapture(join(root, 'canvas.mov'), ui, { ...opts, probe: () => 5 });
  rmSync(join(root, result.file));
  await assert.rejects(short.stop(4000, 9000), (error) => {
    assert.equal(error.capture.coverage.status, 'unknown');
    return true;
  });
});

test('accepts explicit screen rectangles only', () => {
  assert.equal(parseRegion('-1100,20,900,600'), '-1100,20,900,600');
  for (const bad of [
    undefined,
    '',
    '1,2,0,10',
    '0,10,5,1',
    '0,0,5,-2',
    '0,0,2,3 -g',
    '999999,0,10,10',
  ])
    assert.throws(() => parseRegion(bad));
});
test('infers trim from measured tail and checks coverage', () => {
  assert.deepEqual(alignCapture(50.8, 3200, 51000, 52000), { start: 2 });
  assert.throws(() => alignCapture(45, 3200, 51000, 52000), /whole run/);
  assert.throws(() => alignCapture(NaN, 10, 20, 30));
  assert.throws(() => alignCapture(10, 10, 30, 20));
});
test('mocked recorder captures only region, saves once and refuses overwrites', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'region-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const file = join(root, 'example.mov');
  const launch = (cmd, args, options) => {
    assert.equal(cmd, '/usr/sbin/screencapture');
    assert.deepEqual(args.slice(0, -1), ['-v', '-x', '-T0', '-R1,2,900,600']);
    assert.equal(options.stdio[0], 'pipe');
    const child = new EventEmitter();
    child.stderr = new EventEmitter();
    child.kill = (signal) => {
      assert.equal(signal, 'SIGINT');
      writeFileSync(args.at(-1), 'sample');
      child.emit('close', 0, null);
    };
    return child;
  };
  const options = { launch, probe: () => 8, preroll: 0, tail: 0, now: () => 10000 };
  const handle = await startCapture(file, '1,2,900,600', options);
  const stop = handle.stop(4000, 9000);
  assert.equal(handle.stop(4000, 9000), stop);
  const coverage = await stop;
  assert.equal(coverage.start, 2);
  assert.equal(coverage.coverage.status, 'estimated_complete');
  assert.equal(coverage.coverage.duration_seconds, 8);
  assert.equal(readFileSync(file, 'utf8'), 'sample');
  await assert.rejects(startCapture(file, '1,2,900,600', options), /overwrite/);
  const cancelled = await startCapture(join(root, 'cancel.mov'), '1,2,900,600', options);
  assert.equal((await cancelled.cancel()).coverage.status, 'unknown');
  assert.equal(readFileSync(join(root, 'cancel.mov'), 'utf8'), 'sample');
});

test('preserves and reports early closure during failed or completed attempts', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'early-capture-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const cancel of [true, false]) {
    const file = join(root, cancel ? 'cancel.mov' : 'stop.mov');
    let child, movie;
    const launch = (cmd, args) => {
      movie = args.at(-1);
      child = new EventEmitter();
      child.stderr = new EventEmitter();
      child.kill = () => {};
      return child;
    };
    const handle = await startCapture(file, '1,2,900,600', {
      launch,
      preroll: 0,
      tail: 0,
      now: () => 10000,
      probe: () => 2,
    });
    writeFileSync(movie, 'partial');
    child.emit('close', 0, null);
    await assert.rejects(cancel ? handle.cancel(4000, 9000) : handle.stop(4000, 9000), (error) => {
      assert.match(error.message, /ended early/);
      assert.equal(error.capture.coverage.status, 'short');
      assert.equal(error.capture.coverage.duration_seconds, 2);
      assert.equal(error.capture.coverage.duration_shortfall_seconds, 3);
      return true;
    });
    assert.equal(readFileSync(file, 'utf8'), 'partial');
  }
});

test('normal stop rejects unprobed or short capture while preserving it', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'unknown-capture-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const short of [false, true]) {
    const file = join(root, short ? 'short.mov' : 'unprobed.mov');
    const launch = (cmd, args) => {
      const child = new EventEmitter();
      child.stderr = new EventEmitter();
      child.kill = () => {
        writeFileSync(args.at(-1), 'partial');
        child.emit('close', 0, null);
      };
      return child;
    };
    const handle = await startCapture(file, '1,2,900,600', {
      launch,
      preroll: 0,
      tail: 0,
      now: () => 10000,
      probe: () => {
        if (!short) throw Error('unreadable');
        return 2;
      },
    });
    await assert.rejects(handle.stop(4000, 9000), (e) => {
      assert.equal(e.capture.coverage.status, short ? 'short' : 'unknown');
      if (short) assert.equal(e.capture.coverage.duration_shortfall_seconds, 3);
      return true;
    });
    assert.equal(readFileSync(file, 'utf8'), 'partial');
  }
});

test('reports capture termination before the run starts', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'before-start-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const file = join(root, 'partial.mov');
  const launch = (cmd, args) => {
    const child = new EventEmitter();
    child.stderr = new EventEmitter();
    child.kill = () => {};
    queueMicrotask(() => {
      writeFileSync(args.at(-1), 'partial');
      child.emit('close', 0, null);
    });
    return child;
  };
  await assert.rejects(
    startCapture(file, '1,2,900,600', { launch, preroll: 20 }),
    (e) => e.capture.coverage.ended_before_start === true,
  );
  assert.equal(readFileSync(file, 'utf8'), 'partial');
});

test('preserves partial capture and surfaces failed exit on cancel', async (t) => {
  const root = mkdtempSync(join(tmpdir(), 'failed-capture-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const file = join(root, 'partial.mov');
  const launch = (cmd, args) => {
    const child = new EventEmitter();
    child.stderr = new EventEmitter();
    child.kill = () => {
      writeFileSync(args.at(-1), 'partial');
      child.emit('close', 1, null);
    };
    return child;
  };
  const handle = await startCapture(file, '1,2,900,600', {
    launch,
    preroll: 0,
    probe: () => {
      throw Error('bad file');
    },
  });
  await assert.rejects(handle.cancel(), (e) => e.capture.coverage.status === 'unknown');
  assert.equal(readFileSync(file, 'utf8'), 'partial');
});
