import { stripVTControlCharacters } from 'node:util';
import { codexProfile } from './codex-profile.mjs';

// CLI 0.179.0 omits the configured profile from normal --json output.
// Inspect only the CLI's local startup record for the same ephemeral thread.
// No export destination, persisted session, log, ID or free-form text is added.
export const localTrace = 'warn,codex_otel.trace_safe=info';
export function runtimeProfile(stderr) {
  let partial = '',
    overflow = false,
    thread;
  const entries = new Map();
  function scan(line) {
    const text = stripVTControlCharacters(line);
    if (
      !/^\S+\s+INFO\s+.*?\bcodex_otel\.trace_safe: event\.name="codex\.conversation_starts" /.test(
        text,
      )
    )
      return;
    const fields = text.split(' ');
    const field = (name) => {
      const parts = fields.filter((s) => s.startsWith(name + '='));
      if (parts.length !== 1) return '';
      return parts[0].slice(name.length + 1).replace(/^"([^"]*)"$/, '$1');
    };
    const id = field('conversation.id');
    if (!id || field('originator') !== 'codex_exec') return;
    // Bound unrelated starts without losing later conflicts for a known ID.
    if (entries.size >= 32 && !entries.has(id)) return;
    const valid =
      field('provider_name') === 'OpenAI' &&
      field('auth_mode') === 'Chatgpt' &&
      field('model') === codexProfile.model &&
      field('reasoning_effort') === codexProfile.effort;
    entries.set(id, valid && entries.get(id) !== false);
  }
  function receive(chunk) {
    for (const part of chunk.toString('utf8').split(/(?<=\n)/)) {
      if (partial.length + part.length > 32768) overflow = true;
      if (!overflow) partial += part;
      if (part.endsWith('\n')) {
        if (!overflow) scan(partial.trimEnd());
        partial = '';
        overflow = false;
      }
    }
  }
  stderr?.on('data', receive);
  return {
    observe(e) {
      if (e?.type !== 'thread.started') return;
      // A single ephemeral invocation must identify exactly one thread.
      thread =
        thread === undefined && typeof e.thread_id === 'string' && e.thread_id.trim()
          ? e.thread_id
          : null;
    },
    apply(report) {
      if (partial && !overflow) scan(partial.trimEnd());
      if (!entries.has(thread)) return;
      if (!entries.get(thread)) {
        report.reasons.push('Unexpected Codex runtime profile.');
        return;
      }
      report.observed_model = codexProfile.model;
      report.observed_effort = codexProfile.effort;
      report.profile_source = 'codex_cli_conversation_start';
    },
    dispose() {
      stderr?.off('data', receive);
      entries.clear();
      partial = '';
      thread = undefined;
      overflow = false;
    },
  };
}
