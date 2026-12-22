// Inspect only structured signals. Never persist CLI payloads, IDs, tool
// names, error messages, account details, URLs or server instructions.
import { digest } from './protocol.mjs';
import { defaultProfile } from './profiles.mjs';

export function streamAudit(fail, { model, effort } = defaultProfile) {
  const errors = new Set();
  let unnamedErrors = 0,
    retries = 0,
    denials = 0,
    init = null,
    cliVersion = null;
  const prefix = 'mcp__sheet__';
  const permits = (name) =>
    typeof name === 'string' && name.startsWith(prefix) && name.length > prefix.length;

  function checkInit(event) {
    if (init) return fail('Multiple initialization events.');
    init = {
      model_matches: null,
      permission_mode_matches: null,
      effort_matches: null,
      connection_matches: null,
      tools_match: null,
      tool_count: null,
      tool_names_sha256: null,
    };
    if (
      typeof event.claude_code_version === 'string' &&
      /^\d+\.\d+\.\d+$/.test(event.claude_code_version)
    )
      cliVersion = event.claude_code_version;
    const check = (names, expected, field, reason) => {
      const reported = names.filter((k) => Object.hasOwn(event, k));
      if (reported.length) {
        init[field] = reported.every((k) => event[k] === expected);
        if (!init[field]) fail(reason);
      }
    };
    check(['model'], model, 'model_matches', 'Unexpected initialization model.');
    check(
      ['permissionMode', 'permission_mode'],
      'dontAsk',
      'permission_mode_matches',
      'Unexpected permission mode.',
    );
    check(['effort'], effort, 'effort_matches', 'Unexpected initialization effort.');
    if (Object.hasOwn(event, 'mcp_servers')) {
      const servers = event.mcp_servers;
      init.connection_matches =
        Array.isArray(servers) &&
        servers.length === 1 &&
        servers[0]?.name === 'sheet' &&
        servers[0]?.status === 'connected';
      if (!init.connection_matches) fail('Unexpected or disconnected MCP configuration.');
    }
    if (Object.hasOwn(event, 'tools')) {
      const names = event.tools;
      init.tools_match = Array.isArray(names) && names.length > 0 && names.every(permits);
      if (Array.isArray(names) && names.every((name) => typeof name === 'string')) {
        init.tool_count = names.length;
        init.tool_names_sha256 = digest(JSON.stringify([...names].sort()));
      }
      if (!init.tools_match) fail('Unexpected initialization tool list.');
    }
  }

  function observe(event) {
    if (event.type === 'system' && event.subtype === 'init') checkInit(event);
    const retry = event.type === 'system' && event.subtype === 'api_retry';
    if (retry) retries++;
    if (event.subtype === 'permission_denied' || event.permission_denials?.length) {
      denials++;
      fail('A tool permission was denied.');
    }
    if (event.type === 'user') {
      const blocks = Array.isArray(event.message?.content)
        ? event.message.content.filter((b) => b?.type === 'tool_result')
        : [];
      const flagged = blocks.filter((b) => b.is_error || b.isError);
      // Some transports attach a structured flag to the result envelope.
      // Do not count it twice when the corresponding block is also flagged.
      if (!flagged.length && (event.tool_use_result?.isError || event.tool_use_result?.is_error))
        flagged.push(blocks.length === 1 ? blocks[0] : event.tool_use_result);
      for (const block of flagged) {
        if (typeof block.tool_use_id === 'string' && block.tool_use_id.trim())
          errors.add(block.tool_use_id);
        else unnamedErrors++;
        fail('A tool returned an error.');
      }
    }
    // A transport retry is counted and timed. Its transient HTTP status alone
    // does not indicate a failed tool call or a failed final response.
    if (
      event.type === 'error' ||
      event.is_error ||
      event.subtype === 'error' ||
      (!retry && (event.error || event.api_error_status || event.errors?.length))
    )
      fail('Claude Code reported an error.');
  }

  function report() {
    return {
      cli_version: cliVersion,
      init,
      tool_errors: errors.size + unnamedErrors,
      permission_denial_events: denials,
      api_retries: retries,
    };
  }
  return { observe, report, permits };
}
