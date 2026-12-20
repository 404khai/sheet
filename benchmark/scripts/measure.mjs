import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createMeter } from './meter.mjs';
import { settingSources } from './protocol.mjs';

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

export async function measure(
  args,
  cwd,
  { launch = spawn, now = () => performance.now(), display = process.stdout.isTTY } = {},
) {
  const meter = createMeter();
  const env = launchEnvironment();
  const options = { cwd, stdio: ['ignore', 'pipe', 'ignore'], env };
  const started = now();
  const child = launch('claude', args, options);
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
          live.toLocaleString('en-US') +
          ' tokens    ',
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
      if (event?.type === 'result') ended ??= at;
      live = meter.push(event, (at - started) / 1000);
    }
    const code = await closed;
    const report = meter.finish(code);
    if (invalid) report.reasons.push('Invalid JSON in stream.');
    if (interrupted) report.reasons.push('Interrupted by operator.');
    if (report.reasons.length) report.status = 'excluded';
    return { report, started, ended };
  } finally {
    clearInterval(timer);
    if (display) process.stdout.write('\n');
    process.removeListener('SIGINT', interrupt);
    if (child.exitCode === null && !child.killed && !child.signalCode) child.kill('SIGTERM');
  }
}
