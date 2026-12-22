import { pathToFileURL } from 'node:url';
import { attempts } from './attempts.mjs';
import { checks, interventions, evaluate } from './review.mjs';
import { isDeepStrictEqual } from 'node:util';
import { digest, brief, instructions, templateHash } from './protocol.mjs';
import { savedProfile } from './profiles.mjs';
import { fields, total } from './meter.mjs';
import { validCodexUsage } from './codex-meter.mjs';

function validUsage(profile, config, report) {
  if (profile.engine === 'codex')
    return (
      typeof config.cli_version === 'string' &&
      config.cli_version === report.cli_version &&
      report.observed_effort === profile.effort &&
      validCodexUsage(report.usage) &&
      report.tokens === report.usage.input_tokens + report.usage.output_tokens
    );
  return (
    Number.isSafeInteger(report.api_retries) &&
    report.api_retries >= 0 &&
    fields.every((k) => Number.isSafeInteger(report.usage?.[k]) && report.usage[k] >= 0) &&
    report.tokens === total(report.usage)
  );
}

// Time and token medians use only confirmed results. Every other attempt stays
// in the denominator and in the individual listing.
function median(values) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

const captureMethod = (config) => config.capture_method ?? (config.video ? 'region' : 'off');

// Select a build and capture mode, never a subset of its outcomes.
export function series(rows, reference) {
  if (!reference) return rows;
  const anchor = rows.find((r) => r.id === reference)?.config;
  if (!anchor?.sheet_mcp_sha256) throw Error('No recorded Sheet build for ' + reference);
  return rows.filter(({ config }) =>
    config.protocol === anchor.protocol &&
    config.sheet_mcp_sha256 === anchor.sheet_mcp_sha256 && captureMethod(config) === captureMethod(anchor),
  );
}

export function summarize(rows) {
  if (new Set(rows.map((r) => r.config.protocol)).size > 1)
    throw Error('Different agents. Summarize each series separately.');
  const configs = new Set();
  const systems = new Set();
  const contexts = new Set();
  const versions = new Set();
  const builds = new Set();
  const advertised = new Set();
  for (const { config, report, review, status, id } of rows) {
    const profile = savedProfile(config);
    if (
      config.requested_model !== profile.model ||
      config.effort !== profile.effort ||
      (config.engine ?? 'claude') !== profile.engine ||
      config.provider !== profile.provider ||
      config.approvals_reviewer !== profile.approvals_reviewer ||
      config.prompt !== brief ||
      config.prompt_sha256 !== digest(brief) ||
      config.tool !== 'Sheet' ||
      config.adapter !== 'sheet' ||
      config.instructions_sha256 !== digest(instructions) ||
      config.launch_template_sha256 !== templateHash(profile) ||
      typeof config.sheet_mcp_sha256 !== 'string' ||
      !/^[a-f0-9]{64}$/.test(config.sheet_mcp_sha256) ||
      ![config.os, config.os_release, config.architecture, config.node].every(
        (s) => typeof s === 'string' && s.length,
      ) ||
      typeof config.video !== 'boolean' ||
      (config.capture_method !== undefined && (!config.video || !['external_window', 'window'].includes(config.capture_method)))
    )
      throw Error('Incompatible benchmark settings in ' + id);
    configs.add(captureMethod(config));
    contexts.add(JSON.stringify(config.context ?? null));
    if (report) {
      for (const field of ['tool_errors', 'permission_denial_events', 'api_retries']) {
        if (
          Object.hasOwn(report, field) &&
          (!Number.isSafeInteger(report[field]) || report[field] < 0)
        )
          throw Error('Invalid event counter in ' + id);
      }
    }
    systems.add(JSON.stringify([config.os, config.os_release, config.architecture, config.node]));
    builds.add(config.sheet_mcp_sha256);
    // Failure before CLI startup provides no CLI version or tool list.
    if (report?.cli_version != null || report?.status === 'pending_review')
      versions.add(report.cli_version ?? null);
    if (report?.status === 'pending_review') {
      const init = report.init;
      if (init && Object.values(init).includes(false))
        throw Error('Unexpected initialization in ' + id);
      advertised.add(JSON.stringify(init ?? null));
    }
    // Recompute the decision from the checklist before counting a completion.
    if (report && !['pending_review', 'excluded'].includes(report.status))
      throw Error('Unknown measurement status in ' + id);
    if (review) {
      const answers =
        report?.status === 'pending_review' ? checks.map((q) => review.checks?.[q]) : [];
      const observations = interventions.map((q) => review.interventions?.[q]);
      if (typeof review.reviewed_at !== 'string') throw Error('Missing review time in ' + id);
      const expected = evaluate(
        { report, status: report?.status },
        answers,
        observations,
        review.reviewed_at,
      );
      if (!isDeepStrictEqual(review, expected)) throw Error('Inconsistent review in ' + id);
    }
    if (
      status !==
      (review ? (review.accepted ? 'accepted' : 'excluded') : (report?.status ?? 'interrupted'))
    )
      throw Error('Inconsistent status in ' + id);
    if (
      status === 'accepted' &&
      (report?.status !== 'pending_review' ||
        !Array.isArray(report.reasons) ||
        report.reasons.length ||
        report.tool_errors !== 0 ||
        report.permission_denial_events !== 0 ||
        (config.video &&
          (report.capture?.coverage?.status !== 'estimated_complete' ||
            !Number.isFinite(report.capture?.coverage?.duration_seconds) ||
            report.capture.coverage.duration_seconds < report.seconds)) ||
        !Number.isSafeInteger(report.document?.revision) || report.document.revision < 1 ||
        !Number.isSafeInteger(report.document?.roots) || report.document.roots < 1 ||
        report.observed_model !== profile.model ||
        !validUsage(profile, config, report) ||
        !Number.isFinite(report.seconds) ||
        report.seconds <= 0 ||
        !Number.isSafeInteger(report.tokens) ||
        report.tokens <= 0)
    )
      throw Error('Inconsistent accepted measurement in ' + id);
  }
  if (configs.size > 1)
    throw Error('Different capture settings. Summarize each series separately.');
  if (contexts.size > 1)
    throw Error(
      'Different detected settings or instruction files. Summarize each series separately.',
    );
  if (systems.size > 1)
    throw Error('Different OS, architecture or Node versions. Summarize each series separately.');
  if (versions.size > 1)
    throw Error(
      'Different CLI versions or missing version evidence. Summarize each series separately.',
    );
  if (builds.size > 1 || advertised.size > 1)
    throw Error('Different Sheet builds or MCP tool lists. Summarize each series separately.');
  const accepted = rows.filter((r) => r.status === 'accepted');
  return {
    tool: 'Sheet',
    attempts: rows.length,
    accepted: accepted.length,
    excluded: rows.filter((r) => r.status === 'excluded').length,
    pending: rows.filter((r) => r.status === 'pending_review').length,
    interrupted: rows.filter((r) => r.status === 'interrupted').length,
    tool_errors: rows.reduce((n, r) => n + (r.report?.tool_errors ?? 0), 0),
    extra_errors_seen: rows.filter((r) => r.review?.interventions?.[interventions[3]] === true).length,
    // Codex reports no reliable retry count.
    api_retries: rows[0] && savedProfile(rows[0].config).engine === 'codex'
      ? null
      : rows.reduce((n, r) => n + (r.report?.api_retries ?? 0), 0),
    median_seconds: median(accepted.map((r) => r.report.seconds)),
    median_tokens: median(accepted.map((r) => r.report.tokens)),
  };
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    const all = attempts();
    const rows = series(all, process.argv[2]);
    if (!rows.length) console.log('No Sheet attempts.');
    else {
      if (rows.length < all.length)
        console.log('Same agent, build and capture method as', process.argv[2], '·', rows.length, 'of', all.length, 'attempts');
      const summary = summarize(rows);
      for (const { id, status, report } of rows) {
        console.log(id, status, ...(report?.reasons ?? []));
        if (report?.seconds != null)
          console.log({ seconds: report.seconds, tokens: report.tokens, ...report.usage });
      }
      console.table([summary]);
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
