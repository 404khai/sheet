import { accessSync, constants, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createInterface } from 'node:readline/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { binary, brief, digest, makeArgs } from './protocol.mjs';
import { defaultProfile, profileFor, profiles } from './profiles.mjs';
import { codexPreflight } from './codex-profile.mjs';
import { selectWindow } from './window.mjs';
import { contextSignals, createAttempt, save, settings } from './attempts.mjs';
import { inspectSheet, prepareSheet } from './sheet.mjs';
import { startCapture, windowCapture } from './capture.mjs';
import { regionPrompt } from './region.mjs';
import { checkLogin, launchEnvironment, measure } from './measure.mjs';

export async function recordAttempt(
  { dir, cwd, id, binaryHash, region, context, profile = defaultProfile, version = null },
  { capture = startCapture, run = measure, inspect = inspectSheet, countdown = 4000 } = {},
) {
  const launch = Object.freeze(makeArgs(dir, profile));
  save(join(dir, 'settings.json'), {
    ...settings(dir, launch, Boolean(region), binaryHash, profile),
    ...(region === 'window' ? { capture_method: 'external_window' } : {}),
    ...(region === 'native_window' ? { capture_method: 'window' } : {}),
    context,
    ...(version ? { cli_version: version } : {}),
  });
  let recorder, report, started, ended;
  let stage = 'The Signal design was not verified as blank.';
  try {
    await wait(countdown);
    const before = inspect(dir, id);
    if (before.revision !== 0 || before.roots !== 0) throw Error(stage);
    stage = 'Capture did not start.';
    if (region) recorder = await capture(join(dir, 'canvas.mov'), region);
    stage = 'The process could not be measured.';
    ({ report, started, ended } = await run(launch, cwd, { profile }));
  } catch (error) {
    report ??= {
      reasons: [],
      seconds: null,
      tokens: null,
      usage: null,
      events: [],
      observed_model: null,
    };
    report.reasons.push(stage);
    report.status = 'excluded';
    if (!recorder && error?.capture) report.capture = error.capture;
  }
  if (recorder) {
    // Preserve the original measurement and its reasons, even when the
    // recorder has already exited or its failed take is missing frames.
    try {
      report.capture =
        report.status === 'excluded'
          ? await recorder.cancel(started, ended)
          : await recorder.stop(started, ended);
      if (report.capture?.coverage?.status !== 'estimated_complete')
        throw Error('Unverified capture coverage.');
    } catch (error) {
      if (error?.capture) report.capture = error.capture;
      report.reasons.push('Capture ended early or could not be aligned.');
      report.status = 'excluded';
    }
  }
  if (report.status === 'pending_review') {
    try {
      report.document = inspect(dir, id);
      if (report.document.revision < 1 || report.document.roots < 1)
        report.reasons.push('The original Signal canvas is still empty.');
    } catch {
      report.reasons.push('Could not verify edits to the original Signal canvas.');
    }
    if (report.reasons.length) report.status = 'excluded';
  }
  if (version) report.cli_version = version;
  save(join(dir, 'measurement.json'), report);
  return report;
}

async function main(argv) {
  if (!argv.length || argv[0] === '--help') {
    console.log('Usage: npm run record -- sheet [--profile ID] [--no-video | --video | --window | --window-video]');
    for (const p of Object.values(profiles)) console.log(' ', p.id, '·', p.model, '·', p.effort, 'effort');
    console.log('Requires interactive confirmation. Video is off by default.');
    return;
  }
  const [key, ...rest] = argv;
  let profile = defaultProfile;
  if (rest[0] === '--profile') profile = profileFor(rest.splice(0, 2)[1] ?? '');
  const [flag = '--no-video'] = rest;
  if (key !== 'sheet' || rest.length > 1 || !['--video', '--no-video', '--window', '--window-video'].includes(flag))
    throw Error('Only Sheet is supported. See npm run record -- --help.');
  if (!process.stdin.isTTY) throw Error('Use an interactive terminal to confirm a live attempt.');
  const video = flag !== '--no-video';
  const external = flag === '--window-video';
  const native = flag === '--window';
  const codex = profile.engine === 'codex';
  if (video && process.platform !== 'darwin') throw Error('Video requires macOS.');
  try {
    accessSync(binary, constants.X_OK);
  } catch {
    throw Error('Build sheet-mcp first. See benchmark/README.md.');
  }
  console.log('Sheet ·', profile.model, '·', profile.effort, 'effort');
  console.log(brief);
  const cwd = mkdtempSync(join(tmpdir(), 'sheet-signal-'));
  const ui = createInterface({ input: process.stdin, output: process.stdout });
  let recorder;
  try {
    const version = codex ? codexPreflight(launchEnvironment()) : null;
    if (!codex) checkLogin(cwd);
    const context = contextSignals(cwd, undefined, undefined, profile.engine);
    const found = Object.keys(context).filter((key) => context[key]);
    if (found.length) console.log('Possible additional context', found.join(', '));
    console.log('One attempt uses your ' + (codex ? 'Codex' : 'Claude Code') + ' account and edits a fresh, isolated Sheet design.');
    if ((await ui.question('Type ready to proceed, or Return to cancel > ')).trim() !== 'ready')
      return;
    const dir = createAttempt();
    const binaryHash = digest(readFileSync(binary));
    const id = prepareSheet(dir);
    console.log('Attempt', basename(dir));
    let region = null;
    if (video) {
      console.log('In another terminal, open Signal as described in the README using this folder');
      console.log(join(dir, 'sheet'));
      if (native) {
        await ui.question('Open the blank Signal canvas, then press Return > ');
        recorder = await selectWindow(ui);
        region = 'native_window';
      } else if (external) {
        region = 'window';
        console.log('Start a silent recording of only the Sheet window now. Keep recording until prompted.');
      } else {
        region = await regionPrompt(ui);
        console.log('Recording only', region, 'without audio.');
      }
      if ((await ui.question('Type start to record, or Return to cancel > ')).trim() !== 'start')
        return;
    }
    if (!external) ui.close();
    console.log(video ? 'Starting in four seconds. Bring the canvas forward.' : 'Starting in four seconds.');
    const report = await recordAttempt({ dir, cwd, id, binaryHash, region, context, profile, version }, {
      capture: native ? (file) => recorder.start(file) : external ? (file) => windowCapture(file, ui) : startCapture,
    });
    console.log('Saved to', dir);
    if (report.status === 'excluded') {
      console.log('Excluded.', report.reasons.join(' '));
      process.exitCode = 1;
    } else {
      console.log('Pending review.', report.seconds.toFixed(2), 's,', report.tokens, 'tokens');
    }
    console.log('Review with npm run review -- ' + basename(dir));
  } finally {
    ui.close();
    recorder?.cleanup();
    rmSync(cwd, { recursive: true, force: true });
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url)
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
