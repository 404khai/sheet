import { spawnSync } from 'node:child_process';
import { profiles } from './profiles.mjs';

// Requested settings. runtime-profile.mjs checks what the CLI says it used.
export const codexProfile = profiles.astra;

// Codex parses each -c value as TOML. Only fixed keys and JSON-quoted
// single-line TOML strings, booleans and arrays of strings are used here.
export function codexArgs(server, instructions, prompt, profile = codexProfile) {
  const args = [
    'exec',
    '--json',
    '--ephemeral',
    '--skip-git-repo-check',
    '--ignore-user-config',
    '--strict-config',
    '--sandbox',
    'read-only',
    '--model',
    profile.model,
  ];
  const set = (name, value) => args.push('-c', name + '=' + JSON.stringify(value));
  set('model_provider', profile.provider);
  set('model_reasoning_effort', profile.effort);
  // Noninteractive exec cannot ask a person to approve a write. Review each
  // request in this process only. A denial still excludes the attempt.
  set('approvals_reviewer', profile.approvals_reviewer);
  set('web_search', 'disabled');
  set('features.apps', false);
  set('features.plugins', false);
  set('features.multi_agent', false);
  set('features.shell_tool', false);
  set('project_doc_max_bytes', 0);
  set('mcp_servers.sheet.command', server.command);
  set('mcp_servers.sheet.args', server.args);
  for (const [key, value] of Object.entries(server.env)) set('mcp_servers.sheet.env.' + key, value);
  set('mcp_servers.sheet.required', true);
  set('developer_instructions', instructions);
  return [...args, '--', prompt];
}

// Keep login reports in memory, and never copy account details to an attempt.
// This only checks existing sign-in. No login flow, fallback or setup command.
export function codexPreflight(env, run = spawnSync) {
  const check = (args) => {
    const r = run('codex', args, {
      env,
      encoding: 'utf8',
      timeout: 10000,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    return r.status === 0 ? [r.stdout, r.stderr].join('\n').trim() : '';
  };
  const version = check(['--version']).match(
    /^codex-cli ([0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?)$/,
  )?.[1];
  if (!version) throw Error('Check the installed Codex CLI version before recording.');
  if (!/^(?:logged|signed) in (?:with|using) ChatGPT\b/im.test(check(['login', 'status'])))
    throw Error('An existing ChatGPT sign-in for Codex is required. No attempt started.');
  return version;
}
