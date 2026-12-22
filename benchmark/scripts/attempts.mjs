import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { arch, homedir, platform, release } from 'node:os';
import { isDeepStrictEqual } from 'node:util';
import {
  brief,
  digest,
  instructions,
  makeArgs,
  templateHash,
} from './protocol.mjs';
import { defaultProfile } from './profiles.mjs';

export const root = fileURLToPath(new URL('../runs/', import.meta.url));
export const read = (file) => JSON.parse(readFileSync(file, 'utf8'));
export const save = (file, value) =>
  writeFileSync(file, JSON.stringify(value, null, 2) + '\n', { flag: 'wx', mode: 0o600 });

export function createAttempt(folder = root) {
  mkdirSync(folder, { recursive: true, mode: 0o700 });
  const timestamp = new Date().toISOString().replace(/[:.]/g, '-');
  return mkdtempSync(join(realpathSync(folder), timestamp + '-sheet-'));
}

// Presence only. Do not read or hash personal settings or instructions.
// Configuration can also come from sources this short check cannot detect.
export function contextSignals(cwd, home = homedir(), exists = existsSync, engine = 'claude') {
  const ancestors = [];
  for (let dir = resolve(cwd); ; dir = dirname(dir)) {
    ancestors.push(dir);
    if (dir === dirname(dir)) break;
  }
  const found = (dir, files) => files.some((file) => exists(join(dir, file)));
  if (engine === 'codex') {
    const profile = join(home, '.codex');
    const instructions = ['AGENTS.md', 'AGENTS.override.md'];
    return {
      profile_instructions: found(profile, instructions),
      profile_settings: found(profile, ['config.toml', 'hooks.json']),
      ancestor_instructions: ancestors.some((dir) => found(dir, instructions)),
      ancestor_settings: ancestors.some(
        (dir) => dir !== home && found(join(dir, '.codex'), ['config.toml', 'hooks.json']),
      ),
    };
  }
  const profile = join(home, '.claude');
  return {
    profile_instructions: found(profile, ['CLAUDE.md', 'rules']),
    profile_settings: found(profile, ['settings.json', 'settings.local.json']),
    ancestor_instructions: ancestors.some(
      (dir) =>
        found(dir, ['CLAUDE.md', 'CLAUDE.local.md']) ||
        (dir !== home && found(join(dir, '.claude'), ['CLAUDE.md', 'rules'])),
    ),
    ancestor_settings: ancestors.some(
      (dir) =>
        dir !== home && found(join(dir, '.claude'), ['settings.json', 'settings.local.json']),
    ),
  };
}

export function settings(dir, args, video, binaryHash, profile = defaultProfile) {
  if (!isDeepStrictEqual(args, makeArgs(dir, profile)) || typeof video !== 'boolean')
    throw Error('The launch arguments do not match the benchmark settings.');
  return {
    protocol: profile.protocol,
    tool: 'Sheet',
    adapter: 'sheet',
    sheet_mcp_sha256: binaryHash,
    prompt: brief,
    prompt_sha256: digest(brief),
    ...(profile.engine === 'codex'
      ? { engine: 'codex', provider: profile.provider, approvals_reviewer: profile.approvals_reviewer }
      : {}),
    requested_model: profile.model,
    effort: profile.effort,
    instructions_sha256: digest(instructions),
    launch_template_sha256: templateHash(profile),
    os: platform(),
    os_release: release(),
    architecture: arch(),
    node: process.version,
    video,
  };
}

export function attempts(folder = root) {
  if (!existsSync(folder)) return [];
  const rows = [];
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const dir = join(folder, entry.name);
    const file = (name) => join(dir, name + '.json');
    if (!entry.isDirectory() || !existsSync(file('settings'))) continue;
    const config = read(file('settings'));
    const report = existsSync(file('measurement')) ? read(file('measurement')) : null;
    const review = existsSync(file('review')) ? read(file('review')) : null;
    let status = report?.status ?? 'interrupted';
    if (status === 'pending_review' && review)
      status = review.accepted === true ? 'accepted' : 'excluded';
    rows.push({ id: entry.name, dir, config, report, review, status });
  }
  return rows.sort((a, b) => a.id.localeCompare(b.id));
}
