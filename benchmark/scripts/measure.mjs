import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createMeter } from './meter.mjs';
import { createCodexMeter, isCodexEnd } from './codex-meter.mjs';
import { codexDiagnostics } from './codex-diagnostics.mjs';
import { localTrace, runtimeProfile } from './runtime-profile.mjs';
import { defaultProfile } from './profiles.mjs';
import { settingSources } from './protocol.mjs';

export const interruptedReason = 'Interrupted by operator.';

// Use an already signed-in CLI. Do not pass unrelated shell variables, API
// keys or model overrides to the agent. HOME still points to the selected
// account and can contain user settings, hooks and instructions.
export function launchEnvironment(source = process.env) {
  const env = {};
  // Claude Code also needs USER to find the signed-in account on macOS.
  for (const key of ['HOME', 'USER', 'PATH', 'TMPDIR', 'LANG', 'LC_ALL', 'LC_CTYPE', 'TZ', 'SHELL']) {
    if (source[key] !== undefined) env[key] = source[key];
  }
  return env;
}

// Check the same environment and settings as the measured process. Never log
// the status payload, which can include private account information.
export function checkLogin(cwd, launch = spawnSync) {
  const result = launch('claude', [...settingSources, 'auth', 'status', '--json'], {
    cwd,
    env: launchEnvironment(),
    stdio: ['ignore', 'pipe', 'ignore'],
    encoding: 'utf8',
    timeout: 10000,
  });
  if (result.error?.code === 'ENOENT')
    throw Error('Claude Code was not found on PATH. Install it before starting an attempt.');
  let loggedIn;
  try {
    loggedIn = JSON.parse(result.stdout)?.loggedIn;
  } catch {
    // The CLI may have printed diagnostics instead of a status object.
  }
  if (loggedIn === false)
    throw Error('Claude Code could not find a login. Run claude auth login and try again. No attempt started.');
  if (loggedIn !== true || result.status !== 0)
    throw Error('Could not verify Claude Code login. Check claude auth status. No attempt started.');
}

// Names of Sheet's own published tools only, never arguments or results.
function sheetCalls(event) {
  const publicName = (name) => typeof name === 'string' && /^[a-zA-Z]{1,40}$/.test(name);
  if (event?.type === 'item.started' && event.item?.type === 'mcp_tool_call')
    return event.item.server === 'sheet' && publicName(event.item.tool) ? [event.item.tool] : [];
  if (event?.type !== 'assistant' || !Array.isArray(event.message?.content)) return [];
  return event.message.content
    .filter((b) => b?.type === 'tool_use' && typeof b.name === 'string' && b.name.startsWith('mcp__sheet__'))
    .map((b) => b.name.slice('mcp__sheet__'.length))
    .filter(publicName);
}

export async function measure(
  args,
  cwd,
  { launch = spawn, now = () => performance.now(), display = process.stdout.isTTY, profile = defaultProfile, onTool } = {},
) {
  const codex = profile.engine === 'codex';
  const meter = codex ? createCodexMeter() : createMeter(profile);
  const env = launchEnvironment();
  if (codex) env.RUST_LOG = localTrace;
  const options = { cwd, stdio: ['ignore', 'pipe', codex ? 'pipe' : 'ignore'], env };
  const started = now();
  const child = launch(codex ? 'codex' : 'claude', args, options);
  const diagnostics = codex ? codexDiagnostics(child.stderr) : null;
  const runtime = codex ? runtimeProfile(child.stderr) : null;
  const calls = [];
  const closed = new Promise((resolve) => {
    child.once('error', () => resolve(null));
    child.once('close', (code) => resolve(code));
  });
  let live = 0,
    ended,
    invalid = false,
    interrupted = false;
  const interrupt = () => {
    interrupted = true;
    child.kill('SIGINT');
  };
  process.once('SIGINT', interrupt);
  const timer =
    display &&
    setInterval(() => {
      process.stdout.write(
        '\r' +
          'Sheet' +
          '   ' +
          (((ended ?? now()) - started) / 1000).toFixed(1) +
          ' s   ' +
          (codex && !live ? 'tokens pending' : live.toLocaleString('en-US') + ' tokens') +
          '    ',
      );
    }, 200);
  try {
    for await (const line of createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      if (!line.trim()) continue;
      const at = now();
      let event;
      try {
        event = JSON.parse(line);
      } catch {
        invalid = true;
        continue;
      }
      if (codex ? isCodexEnd(event) : event?.type === 'result') ended ??= at;
      diagnostics?.observe(event);
      runtime?.observe(event);
      if (event?.type === 'item.completed' && event.item?.type === 'mcp_tool_call' && event.item.server === 'sheet')
        onTool?.(event.item);
      for (const name of sheetCalls(event)) calls.push([(at - started) / 1000, name]);
      live = meter.push(event, (at - started) / 1000);
    }
    const code = await closed;
    const report = meter.finish(code);
    report.tool_calls = calls;
    runtime?.apply(report);
    if (codex && report.status === 'pending_review' && (!report.observed_model || !report.observed_effort))
      report.reasons.push('Unverified Codex runtime profile.');
    if (invalid) report.reasons.push('Invalid JSON in stream.');
    if (interrupted) report.reasons.push(interruptedReason);
    if (report.reasons.length) report.status = 'excluded';
    if (diagnostics && report.status === 'excluded')
      report.codex_failure = diagnostics.failure(code);
    return { report, started, ended };
  } finally {
    runtime?.dispose();
    diagnostics?.dispose();
    clearInterval(timer);
    if (display) process.stdout.write('\n');
    process.removeListener('SIGINT', interrupt);
    if (child.exitCode === null && !child.killed && !child.signalCode) child.kill('SIGTERM');
  }
}
