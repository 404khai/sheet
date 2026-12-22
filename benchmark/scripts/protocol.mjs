import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { codexArgs } from './codex-profile.mjs';
import { defaultProfile, profileFor } from './profiles.mjs';

// The original series. Pass a profile for any other agent.
export const { protocol, model, effort } = defaultProfile;
export const settingSources = ['--setting-sources', 'project'];
export const digest = (value) => createHash('sha256').update(value).digest('hex');
export const brief = readFileSync(new URL('../prompt.txt', import.meta.url), 'utf8').trim();
if (digest(brief) !== '9287028b4d10407591e60bb09bc667293cb8b08ca8b37c5e81f6f53c39345f81')
  throw Error('The Signal brief changed. Restore benchmark/prompt.txt before measuring.');

const executable = process.platform === 'win32' ? 'sheet-mcp.exe' : 'sheet-mcp';
export const binary = fileURLToPath(new URL('../../apps/native/target/debug/' + executable, import.meta.url));
export const instructions =
  'Use only the Sheet MCP connection. Work only on Main in the single blank document returned by listDesigns. ' +
  'Do not share, publish, or comment. Native design tool scripting is allowed.';

export function sheetConfig(dir) {
  return {
    type: 'stdio',
    command: binary,
    args: ['--stdio'],
    env: { SHEET_DATA_DIR: join(dir, 'sheet') },
  };
}

export function makeArgs(dir, profile = defaultProfile) {
  if (profile.engine === 'codex') return codexArgs(sheetConfig(dir), instructions, brief, profile);
  return [
    '-p',
    '--model', profile.model,
    '--effort', profile.effort,
    '--output-format', 'stream-json',
    '--verbose',
    '--no-session-persistence',
    '--disable-slash-commands',
    ...settingSources,
    '--strict-mcp-config',
    '--mcp-config', JSON.stringify({ mcpServers: { sheet: sheetConfig(dir) } }),
    '--tools', '',
    '--allowedTools', 'mcp__sheet',
    '--permission-mode', 'dontAsk',
    '--append-system-prompt', instructions,
    '--', brief,
  ];
}

// Ignore machine-specific and per-attempt paths when comparing settings.
export function templateHash(profile = defaultProfile) {
  const args = makeArgs('ATTEMPT', profile);
  if (profile.engine === 'codex') {
    const prefix = 'mcp_servers.sheet.command=';
    args[args.findIndex((v) => v.startsWith(prefix))] = prefix + JSON.stringify(executable);
    return digest(JSON.stringify(args));
  }
  const config = args.indexOf('--mcp-config') + 1;
  const servers = JSON.parse(args[config]);
  servers.mcpServers.sheet.command = executable;
  args[config] = JSON.stringify(servers);
  return digest(JSON.stringify(args));
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const profile = profileFor(process.argv[2]);
  console.log('Sheet only · 1 attempt ·', profile.model, '·', profile.effort, 'effort');
  console.log(brief);
  console.log('Plan only. No editor, recording or model call.');
}
