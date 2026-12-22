// macOS only. No microphone, system audio, or full-screen fallback.
import { execFileSync, spawn } from 'node:child_process';
import { constants, copyFileSync, existsSync, linkSync, mkdirSync, mkdtempSync, rmdirSync, statSync, unlinkSync } from 'node:fs';
import { basename, dirname, extname, isAbsolute, join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';

export function parseRegion(region) {
  if (typeof region !== 'string' || !/^-?\d+,-?\d+,\d+,\d+$/.test(region.trim()))
    throw new Error('Provide a screen region as x,y,width,height in macOS points.');
  const values = region.trim().split(',').map(Number);
  if (
    !values.every((n) => Number.isSafeInteger(n) && Math.abs(n) <= 65535) ||
    values[2] < 2 ||
    values[3] < 2
  )
    throw new Error('Invalid screen region dimensions or position.');
  return values.join(',');
}

export function alignCapture(duration, startTime, endTime, stopTime) {
  if (
    ![duration, startTime, endTime, stopTime].every(Number.isFinite) ||
    duration <= 0 ||
    startTime < 0 ||
    startTime >= endTime ||
    endTime > stopTime
  )
    throw new Error('Invalid screen recording duration or benchmark timestamps.');
  // Offset from the last frame, so OS startup/encoding delays do not count as design time.
  const start = duration - (stopTime - startTime) / 1000;
  if (start < 0 || start + (endTime - startTime) / 1000 > duration + 0.001)
    throw new Error(
      'The video did not cover the whole run. Verify Screen Recording permission and repeat.',
    );
  return { start: Math.round(start * 1000) / 1000 };
}

function probeDuration(file) {
  const data = JSON.parse(
    execFileSync(
      'ffprobe',
      [
        '-v',
        'error',
        '-show_entries',
        'stream=codec_type,duration:format=duration',
        '-of',
        'json',
        file,
      ],
      { encoding: 'utf8', timeout: 15000 },
    ),
  );
  const video = data.streams?.filter((s) => s.codec_type === 'video');
  if (video?.length !== 1 || data.streams.some((s) => s.codec_type === 'audio'))
    throw new Error('Select the raw recording with one video stream and no audio.');
  return Number(video[0].duration) || Number(data.format?.duration);
}

// A window recorder owns capture permissions. Start it before the countdown
// and keep it running until the measured process exits. The original movie's
// last write approximates its stop time in the measurement's monotonic clock.
export function windowCapture(file, ui, { probe = probeDuration, origin = performance.timeOrigin } = {}) {
  if (probe === probeDuration) execFileSync('ffprobe', ['-version'], { stdio: 'ignore', timeout: 5000 });
  async function finish(started, ended) {
    const source = (await ui.question('Stop the window recording. Enter the original silent movie path > ')).trim();
    const ext = extname(source).toLowerCase();
    if (!isAbsolute(source) || !['.mov', '.mp4'].includes(ext) || !statSync(source).isFile())
      throw Error('Use the absolute path of the original .mov or .mp4 recording.');
    const stopTime = statSync(source).mtimeMs - origin;
    const duration = probe(source);
    const target = join(dirname(file), 'canvas' + ext);
    copyFileSync(source, target, constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
    const result = {
      file: basename(target),
      start: null,
      coverage: {
        status: 'unknown',
        duration_seconds: duration,
        uncertainty: 'Estimated from raw window video duration and final file write time. Verify coverage visually.',
      },
    };
    try {
      result.start = alignCapture(duration, started, ended, stopTime).start;
      result.coverage.status = 'estimated_complete';
    } catch (error) {
      error.capture = result;
      throw error;
    }
    return result;
  }
  return { stop: finish, cancel: finish };
}

export async function startCapture(file, region, options) {
  const rect = parseRegion(region);
  return startMovie(file, '/usr/sbin/screencapture', ['-v', '-x', '-T0', '-R' + rect], options);
}

// Both native recorders share the same preservation, timing and coverage checks.
// The window helper sends a fixed acknowledgement only after recording starts.
export async function startMovie(
  file,
  command,
  args,
  {
    launch = spawn,
    probe = probeDuration,
    preroll = 2000,
    tail = 1000,
    now = () => performance.now(),
    readyTimeout = 0,
  } = {},
) {
  if (!isAbsolute(file) || !/\.mov$/i.test(file))
    throw new Error('Use an absolute .mov output path.');
  if (existsSync(file)) throw new Error('Already recorded. Refusing to overwrite ' + file);
  if (launch === spawn) {
    if (process.platform !== 'darwin') throw new Error('Automatic recording requires macOS.');
    execFileSync('ffprobe', ['-version'], { stdio: 'ignore', timeout: 5000 });
  }
  const parent = dirname(file);
  mkdirSync(parent, { recursive: true });
  const tempDir = mkdtempSync(join(parent, '.capture-'));
  const movie = join(tempDir, 'region.mov');
  // Keep stdin open. A terminal keypress or an EOF can end screencapture early.
  const child = launch(command, [...args, movie], {
    stdio: ['pipe', 'ignore', 'pipe'],
  });
  let diagnostic = '',
    closed = false,
    stopping;
  const ready = Promise.withResolvers();
  child.stderr.on('data', (chunk) => {
    diagnostic = (diagnostic + chunk).slice(-1024);
    if (readyTimeout && /(?:^|\n)window-recording-ready\n/.test(diagnostic)) ready.resolve(true);
  });
  const interrupt = () => {
    if (!closed) child.kill('SIGINT');
  };
  process.once('exit', interrupt);
  const done = new Promise((resolve) => {
    child.once('error', (err) => {
      diagnostic = err.message;
    });
    child.once('close', (code, signal) => {
      closed = true;
      process.removeListener('exit', interrupt);
      resolve({ code, signal });
    });
  });
  const failure = (capture) => {
    // Store only fixed helper codes. OS diagnostics can include private paths.
    if (readyTimeout && capture?.coverage) {
      const failure = diagnostic.split(/\r?\n/).find(line =>
        ['window-target-unavailable','window-target-lost'].includes(line));
      if (failure) {
        capture.coverage.window_failure = failure;
        capture.coverage.status = 'unknown';
        capture.start = null;
      }
    }
    const error = new Error(
      (readyTimeout
        ? 'Window recording failed or ended early. Check the window and macOS Screen Recording access. '
        : 'Screen capture failed or ended early. Check the region and macOS Screen Recording access. ') +
        diagnostic.trim(),
    );
    error.capture = capture;
    return error;
  };
  function preserve() {
    if (existsSync(movie)) {
      // A hard link publishes the finished file atomically without clobbering a concurrent run.
      try {
        linkSync(movie, file);
      } catch (err) {
        throw new Error('Could not publish recording. Original is at ' + movie, { cause: err });
      }
      unlinkSync(movie);
    }
    try {
      rmdirSync(tempDir);
    } catch {
      /* retain any partial recording */
    }
  }
  if (readyTimeout) {
    const deadline = setTimeout(() => ready.resolve(false), readyTimeout);
    const started = await Promise.race([ready.promise, done.then(() => false)]);
    clearTimeout(deadline);
    if (!started && !closed) {
      diagnostic = 'Timed out waiting for the selected window to start recording.';
      interrupt();
      const force = setTimeout(() => {
        if (!closed) child.kill('SIGKILL');
      }, 3000);
      await done;
      clearTimeout(force);
    }
  }
  if (!closed) await Promise.race([done, wait(preroll)]);
  if (closed) {
    preserve();
    throw failure({
      coverage: {
        status: 'unknown',
        duration_seconds: null,
        ended_before_start: true,
        early_exit: true,
        uncertainty: 'Capture ended before the run began.',
      },
    });
  }

  async function finalize(cancel, startTime, endTime) {
    if (!cancel) await Promise.race([done, wait(tail)]);
    const early = closed;
    const stopTime = now();
    interrupt();
    const force = setTimeout(() => {
      if (!closed) child.kill('SIGKILL');
    }, 15000);
    const { code, signal } = await done;
    clearTimeout(force);
    preserve();
    const result = {
      start: null,
      coverage: {
        status: 'unknown',
        duration_seconds: null,
        early_exit: early,
        uncertainty:
          'Container duration and stop-time alignment are estimates, not proof of frame coverage.',
      },
    };
    if (existsSync(file)) {
      try {
        const duration = probe(file);
        if (Number.isFinite(duration) && duration > 0) {
          result.coverage.duration_seconds = duration;
          if (Number.isFinite(startTime) && Number.isFinite(endTime) && endTime > startTime) {
            const measuredSeconds = (endTime - startTime) / 1000;
            if (duration < measuredSeconds) {
              result.coverage.status = 'short';
              result.coverage.duration_shortfall_seconds =
                Math.round((measuredSeconds - duration) * 1000) / 1000;
            }
            try {
              result.start = alignCapture(duration, startTime, endTime, stopTime).start;
              result.coverage.status = early ? 'unknown' : 'estimated_complete';
            } catch {
              result.coverage.uncertainty +=
                ' Duration or timestamps do not establish full coverage.';
            }
          }
        }
      } catch {
        result.coverage.uncertainty += ' The recording could not be probed.';
      }
    }
    if (early || (code !== 0 && code !== 130 && signal !== 'SIGINT') || !existsSync(file))
      throw failure(result);
    if (!cancel && result.coverage.status !== 'estimated_complete') throw failure(result);
    return result;
  }
  return {
    stop: (startTime, endTime) => (stopping ??= finalize(false, startTime, endTime)),
    cancel: (startTime, endTime) => (stopping ??= finalize(true, startTime, endTime)),
  };
}
