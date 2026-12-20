import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createInterface } from 'node:readline/promises';
import { attempts, save } from './attempts.mjs';
import { digest } from './protocol.mjs';

// Inspect the original Sheet document before editing it.
export const checks = [
  'Did this attempt visibly change the intended blank document, confirmed in the editor?',
  'In the original target, one editable 1200 × 800 Signal frame with native layers and system fonts?',
  'Solar Drift by Kei Atlas, playing at 1:24 of 3:48?',
  'Original geometric artwork and a waveform indicating playback progress?',
  'Previous, pause and next controls and three upcoming tracks?',
  'No external assets, app code, extra screens or manual help with the design?',
];
export const interventions = [
  'Was the window or canvas resized, panned, zoomed or reframed during the run?',
  'Did a menu open or another window cross the view?',
  'Did anyone change the design or give extra instructions during the run?',
  'Did you observe any additional tool call fail, even if it later recovered?',
];

export function evaluate(attempt, answers, observations, reviewedAt = new Date().toISOString()) {
  if (
    typeof reviewedAt !== 'string' ||
    !Number.isFinite(Date.parse(reviewedAt)) ||
    new Date(reviewedAt).toISOString() !== reviewedAt
  )
    throw Error('Invalid review time.');
  if (attempt.review || !attempt.report)
    throw Error('Review already saved or measurement missing.');
  const count = attempt.status === 'pending_review' ? checks.length : 0;
  if (
    answers.length !== count ||
    observations.length !== interventions.length ||
    ![...answers, ...observations].every((v) => typeof v === 'boolean')
  )
    throw Error('Incomplete review.');
  return {
    reviewed_at: reviewedAt,
    measurement_sha256: digest(JSON.stringify(attempt.report)),
    accepted: count > 0 && answers.every(Boolean) && !observations[2] && !observations[3],
    checks: Object.fromEntries(answers.map((v, i) => [checks[i], v])),
    interventions: Object.fromEntries(observations.map((v, i) => [interventions[i], v])),
  };
}

async function main(id) {
  const row = attempts().find((r) => r.id === id);
  if (!row || !row.report || row.review)
    throw Error('Choose a measured, unreviewed attempt from npm run summary.');
  const ui = createInterface({ input: process.stdin, output: process.stdout });
  async function ask(question) {
    for (;;) {
      const answer = (await ui.question(question + ' [y/n] ')).trim().toLowerCase();
      if (['yes', 'y', 'n', 'no'].includes(answer)) return answer.startsWith('y');
    }
  }
  try {
    console.log(row.config.tool, row.id, '·', row.status);
    console.log('Inspect the original editor document. Mark unverified requirements as no.');
    const answers = [],
      observations = [];
    if (row.status === 'pending_review') for (const check of checks) answers.push(await ask(check));
    for (const question of interventions) observations.push(await ask(question));
    const review = evaluate(row, answers, observations);
    save(join(row.dir, 'review.json'), review);
    console.log(review.accepted ? 'Accepted.' : 'Excluded.');
  } finally {
    ui.close();
  }
}
if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url)
  main(process.argv[2]).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
