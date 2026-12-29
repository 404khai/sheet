import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { launchEnvironment } from './measure.mjs';
import { sheetConfig } from './protocol.mjs';

// Sheet accepts one JSON-RPC request per line. Setup and inspection run outside
// the measured Claude process, against the same private database as its MCP.
export function callSheet(dir, name, args = {}, execute = execFileSync) {
  const config = sheetConfig(dir);
  const requests = [
    { id: 1, method: 'initialize', params: {
      protocolVersion: '2025-06-18', capabilities: {},
      clientInfo: { name: 'sheet-benchmark', version: '1' },
    } },
    { method: 'notifications/initialized' },
    { id: 2, method: 'tools/call', params: { name, arguments: args } },
  ];
  const input = requests.map((rpc) => JSON.stringify({ jsonrpc: '2.0', ...rpc })).join('\n');
  const output = execute(config.command, config.args, {
    input: input + '\n',
    encoding: 'utf8',
    env: { ...launchEnvironment(), ...config.env },
    stdio: ['pipe', 'pipe', 'ignore'],
    timeout: 15000,
    maxBuffer: 16 * 1024 * 1024,
  });
  const [init, response] = output.trim().split('\n').map((line) => JSON.parse(line));
  const result = response?.result;
  const block = result?.content?.[0];
  if (init?.id !== 1 || !['sheet', 'sheet-dev'].includes(init.result?.serverInfo?.name) || response?.id !== 2 ||
      result?.isError !== false || block?.type !== 'text')
    throw Error('Sheet could not complete ' + (args.op ?? name) + '. Check the local sheet-mcp build.');
  return JSON.parse(block.text);
}

export function prepareSheet(dir, call = callSheet) {
  // Never initialize over an existing catalog, including one from a prior run.
  mkdirSync(sheetConfig(dir).env.SHEET_DATA_DIR, { mode: 0o700 });
  const design = call(dir, 'design', { op: 'createDesign', name: 'Signal' });
  if (typeof design?.id !== 'string' || !design.id || design.revision !== 0)
    throw Error('Sheet did not create a blank Signal design. Check the local build.');
  return design.id;
}

export function inspectSheet(dir, id, call = callSheet) {
  const designs = call(dir, 'context', { op: 'listDesigns' });
  if (!Array.isArray(designs) || designs.length !== 1 || designs[0]?.id !== id)
    throw Error('Expected only the original Signal design in this attempt.');
  const state = call(dir, 'inspect', { op: 'getWebDocument', designId: id });
  const roots = state?.document?.roots;
  if (state?.designId !== id || !Number.isSafeInteger(state.revision) ||
      state.revision < 0 || !Array.isArray(roots))
    throw Error('Sheet could not verify the Signal document. Check the local build.');
  return { revision: state.revision, roots: roots.length };
}
