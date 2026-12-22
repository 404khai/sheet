import { stripVTControlCharacters } from 'node:util';

const approvalBlocked =
  /\bmcp tool call requires approval,? but (?:the )?approval policy is [`'"]?never\b|\b(?:on[- ]request )?approval (?:is )?(?:unavailable|not available|not supported) in non[- ]?interactive (?:exec|mode|sessions?)\b/i;

// A failed MCP call can occur in an otherwise completed model turn. Restrict
// inspection to error fields. Ordinary design text is never an error signal.
export function isMcpApprovalError(event) {
  const item = event?.item;
  if (item?.type !== 'mcp_tool_call' && !['error', 'turn.failed'].includes(event?.type))
    return false;
  const result = item?.result;
  const errors = [event?.error, item?.error, result?.error];
  if (event?.type === 'error') errors.push(event.message);
  if (result?.isError === true || result?.is_error === true) {
    if (Array.isArray(result.content))
      errors.push(...result.content.slice(0, 4).map((v) => v?.text));
  }
  return errors.some((error) => {
    const text = typeof error === 'string' ? error : error?.message;
    return typeof text === 'string' && approvalBlocked.test(text);
  });
}

// Stronger evidence wins even if a generic startup failure arrives first.
// Only the fixed codes can leave this module, never a matched line or substring.
const signatures = [
  [
    'oauth_client_credentials_required',
    /\binvalid_request\b[\s\S]{0,160}\bclient[ _-]id and client[ _-]secret (?:are )?required\b/i,
  ],
  [
    'oauth_refresh_failed',
    /\b(?:oauth token refresh failed|failed to refresh (?:the )?oauth token)\b/i,
  ],
  ['auth_required', /\b(?:auth(?:entication)? required|not logged in|not signed in)\b/i],
  [
    'mcp_startup_timeout',
    /\b(?:mcp (?:startup|client|server)[^\r\n]{0,180}(?:timed out|timeout)|timed out[^\r\n]{0,120}mcp (?:server|client|startup))\b/i,
  ],
  [
    'required_mcp_failed',
    /\b(?:required mcp servers? failed to (?:initialize|start)|failed to (?:initialize|start) required mcp servers?|required mcp startup failed)\b/i,
  ],
];

export function codexDiagnostics(stderr) {
  let best = signatures.length;
  let tail = '';
  let turn = 'not_started';
  let blocked = false;

  function scan(chunk) {
    // A short rolling overlap covers split words without buffering whole lines.
    const raw = tail + chunk.toString('utf8');
    const text = stripVTControlCharacters(raw);
    if (approvalBlocked.test(text)) blocked = true;
    tail = raw.slice(-512);
    for (let i = 0; i < best; i++) {
      if (signatures[i][1].test(text)) {
        best = i;
        break;
      }
    }
  }
  stderr?.on('data', scan);
  // Diagnostics are supplementary. A pipe error carries no trustworthy details.
  stderr?.on('error', () => {});

  function observe(event) {
    if (isMcpApprovalError(event)) blocked = true;
    if (turn === 'completed' || turn === 'failed') return;
    if (event?.type === 'turn.started') turn = 'started';
    if (event?.type === 'turn.completed') turn = 'completed';
    if (event?.type === 'turn.failed') turn = 'failed';
  }

  function failure(code) {
    return {
      exit_code: Number.isSafeInteger(code) ? code : null,
      turn_status: turn,
      diagnostic: blocked
        ? 'mcp_approval_required'
        : turn === 'not_started'
          ? (signatures[best]?.[0] ?? null)
          : null,
    };
  }

  function dispose() {
    stderr?.off('data', scan);
    tail = '';
  }
  return { observe, failure, dispose };
}
