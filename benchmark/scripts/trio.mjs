// A separate series from the upstream Signal benchmark. Use its Codex profile,
// clock, usage accounting and failure checks unchanged for each fresh design.
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline/promises';
import { pathToFileURL } from 'node:url';
import { contextSignals, createAttempt, root, save } from './attempts.mjs';
import { codexArgs, codexPreflight, codexProfile } from './codex-profile.mjs';
import { interruptedReason, launchEnvironment, measure } from './measure.mjs';
import { binary, brief, digest, instructions, sheetConfig } from './protocol.mjs';
import { inspectSheet, prepareSheet } from './sheet.mjs';

export const prompts = Object.freeze({
  Signal: brief,
  Ledger: 'Design one editable iPhone 18 Pro finance app home screen called Ledger on the current blank canvas. Show a balance of $8,420.55, a seven-day spending chart, Send and Request actions, three recent transactions with merchants and amounts, and bottom navigation. Choose the visual direction. Make the numbers easy to scan and the app feel trustworthy. Use native, editable layers and system fonts. No external assets, app code, or extra screens. Check the finished frame once, then reply only “Done”.',
  Meridian: 'Design one editable 1440 × 900 desktop editorial landing page called Meridian on the current blank canvas. It is an independent magazine about architecture and travel. Include a masthead with navigation, a lead feature titled “The Quiet Coast” with original geometric landscape artwork and a Read story action, and three more stories with category and title. Choose the visual direction. Give it a distinct magazine identity and clear reading order. Use native, editable layers and system fonts. No external assets, app code, or extra screens. Check the finished frame once, then reply only “Done”.',
});

export async function attempt(dir, cwd, name, { prepare = prepareSheet, inspect = inspectSheet, run = measure } = {}) {
  if (!Object.hasOwn(prompts, name)) throw Error('Unknown brief.');
  const id = prepare(dir, undefined, name);
  const before = inspect(dir, id);
  if (before.roots || before.revision) throw Error('Expected the original empty design.');
  const args = codexArgs(sheetConfig(dir), instructions, prompts[name]);
  // Keep numeric diagnostics only. Count image blocks separately from text.
  const sizes = [];
  function onTool(item) {
    const blocks = Array.isArray(item.result?.content) ? item.result.content : [];
    sizes.push({
      argument_bytes: Buffer.byteLength(JSON.stringify(item.arguments ?? {})),
      text_bytes: blocks.reduce((n, b) => n + (typeof b?.text === 'string' ? Buffer.byteLength(b.text) : 0), 0),
      images: blocks.filter((b) => b?.type === 'image').length,
    });
  }
  const { report } = await run(args, cwd, { profile: codexProfile, display: false, onTool });
  report.responses = sizes;
  if (!sizes.some((s) => s.images)) report.reasons.push('No Sheet preview was returned.');
  try {
    report.document = inspect(dir, id);
    if (report.document.revision < 1 || report.document.roots !== 1)
      report.reasons.push('Expected one frame in the original design.');
  } catch {
    report.reasons.push('Could not verify the original design.');
  }
  if (report.reasons.length) report.status = 'excluded';
  return report;
}

async function main(argv) {
  console.log(codexProfile.model, codexProfile.effort);
  for (const [name, prompt] of Object.entries(prompts)) console.log(name, prompt);
  if (!argv.length) return;
  if (argv.length !== 1 || argv[0] !== '--live' || !process.stdin.isTTY)
    throw Error('Use node scripts/trio.mjs [--live] in an interactive terminal.');
  const version = codexPreflight(launchEnvironment());
  const build = () => digest(readFileSync(binary));
  const hash = build();
  const ui = createInterface({ input: process.stdin, output: process.stdout });
  try {
    const answer = await ui.question('Three isolated attempts use your Codex quota. Type ready to start > ');
    if (answer.trim() !== 'ready') return;
  } finally {
    ui.close();
  }
  const folder = createAttempt(join(root, 'trio'));
  console.log('Saving private results in', folder);
  save(join(folder, 'settings.json'), {
    prompts, model: codexProfile.model, effort: codexProfile.effort, cli_version: version,
    sheet_mcp_sha256: hash, instructions_sha256: digest(instructions), node: process.version,
  });
  process.exitCode = await runSeries(folder, { build, hash, run: attempt });
}

export async function runSeries(folder, { build, hash, run }) {
  for (const name of Object.keys(prompts)) {
    if (build() !== hash) throw Error('Sheet changed during the series.');
    const dir = createAttempt(join(folder, name));
    const cwd = mkdtempSync(join(tmpdir(), 'sheet-trio-'));
    try {
      console.log('Starting', name);
      save(join(dir, 'context.json'), contextSignals(cwd, undefined, undefined, 'codex'));
      const report = await run(dir, cwd, name);
      let buildProblem;
      try {
        if (build() !== hash) buildProblem = 'Sheet changed during the attempt.';
      } catch {
        buildProblem = 'Could not verify the Sheet executable after the attempt.';
      }
      if (buildProblem) {
        report.status = 'excluded';
        report.reasons.push(buildProblem);
      }
      save(join(dir, 'measurement.json'), report);
      console.log(name, report.status, report.seconds, 'seconds,', report.tokens, 'tokens,',
        report.tool_calls.length, 'calls,', report.tool_errors, 'errors.', report.reasons.join(' '));
      // Ctrl-C can arrive after the final usage event but before the CLI exits.
      if (report.reasons.includes(interruptedReason)) return 130;
      if (buildProblem) return 1;
      if (!report.tokens) throw Error('No measured usage. Check the diagnostics before continuing.');
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  }
  console.log('Inspect the original frames and check each brief before comparing.');
  return 0;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url)
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
