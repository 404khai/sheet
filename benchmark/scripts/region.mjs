import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { parseRegion } from './capture.mjs';
function location() {
  const output = execFileSync(
    '/usr/bin/swift',
    [fileURLToPath(new URL('./point.swift', import.meta.url))],
    { encoding: 'utf8', timeout: 30000 },
  );
  return output.trim().split(',').map(Number);
}
export async function regionPrompt(ui, prev, read = location) {
  const reply = (
    await ui.question(
      'Return to ' +
        (prev ? 'reuse ' + prev : 'pick the canvas') +
        ', p to pick two corners, or enter x,y,width,height > ',
    )
  ).trim();
  if (!reply && prev) return parseRegion(prev);
  if (reply && reply !== 'p') return parseRegion(reply);
  try {
    console.log(
      'Keep Terminal focused. Move the pointer without clicking. Hold still until the next prompt.',
    );
    await ui.question('Point to the top left of the canvas, then press Return > ');
    const [x, y] = read();
    await ui.question('Point to the bottom right, then press Return > ');
    const [right, bottom] = read();
    return parseRegion([x, y, right - x, bottom - y].join(','));
  } catch {
    return parseRegion(
      await ui.question('Could not read the corners. Enter x,y,width,height in macOS points > '),
    );
  }
}
