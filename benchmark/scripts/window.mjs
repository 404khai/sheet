import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startMovie } from './capture.mjs';

// The debug build identifies itself as Sheet Dev, in or out of its app bundle.
const bundleId = 'design.sheet.desktop.dev';

function compile() {
  if (process.platform !== 'darwin') throw Error('Window recording requires macOS 15 or later.');
  const folder = mkdtempSync(join(tmpdir(), 'benchmark-window-'));
  const binary = join(folder, 'recorder');
  let removed = false;
  const cleanup = () => {
    if (!removed) rmSync(folder, { recursive: true });
    removed = true;
    process.removeListener('exit', cleanup);
  };
  process.once('exit', cleanup);
  try {
    execFileSync(
      '/usr/bin/swiftc',
      [
        '-parse-as-library',
        '-O',
        '-o',
        binary,
        fileURLToPath(new URL('./window.swift', import.meta.url)),
      ],
      { stdio: 'pipe', timeout: 90000 },
    );
    return { binary, cleanup };
  } catch {
    cleanup();
    throw Error('Cannot compile the window recorder. Check Swift and the macOS 15 or newer SDK.');
  }
}

function list(binary, bundleId) {
  try {
    const raw = execFileSync(binary, ['list', bundleId], {
      encoding: 'utf8',
      timeout: 15000,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    return JSON.parse(raw);
  } catch {
    throw Error(
      'Cannot list windows. Check macOS 15 or later and existing Screen Recording access.',
    );
  }
}

function recorder({ id, bundleId, pid = 0 }, helper) {
  if (
    !Number.isInteger(id) ||
    id < 1 ||
    id > 0xffffffff ||
    !Number.isInteger(pid) ||
    pid < 0 ||
    pid > 0x7fffffff ||
    typeof bundleId !== 'string' ||
    !/^[a-zA-Z0-9][a-zA-Z0-9.-]+$/.test(bundleId)
  )
    throw Error('Invalid window identity.');
  const args = ['record', bundleId, String(id), String(pid)];
  return {
    start: (file) => startMovie(file, helper.binary, args, { readyTimeout: 15000 }),
    cleanup: helper.cleanup,
  };
}

export async function selectWindow(
  ui,
  { build = compile, windows = list, log = console.log } = {},
) {
  const helper = build();
  try {
    const choices = windows(helper.binary, bundleId);
    if (!choices.length) throw Error('No editor window found. Open the target in the desktop app.');
    // Never use the frontmost window as a fallback. Titles are shown locally
    // during setup only. Do not retain the list or pass titles into the movie.
    log('Select the editor window. Its contents and tabs will be recorded.');
    choices.forEach(({ title }, i) => {
      const name = title
        .replace(/[\p{Cc}\p{Cf}]/gu, ' ')
        .trim()
        .slice(0, 140);
      log(String(i + 1) + '. ' + (name || '(untitled window)'));
    });
    const reply = (await ui.question('Window number, or Return to cancel > ')).trim();
    if (!/^[1-9]\d*$/.test(reply) || !choices[Number(reply) - 1])
      throw Error('No valid window selected. Recording cancelled.');
    const { id, pid } = choices[Number(reply) - 1];
    if (!Number.isInteger(pid) || pid < 1) throw Error('Missing editor process identity.');
    return recorder({ id, pid, bundleId }, helper);
  } catch (error) {
    helper.cleanup();
    throw error;
  }
}
