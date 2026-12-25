// Motion as plain CSS: `@keyframes` found in stylesheets, and the ones the `motion` package's
// props describe. Nothing here runs over time; Play and exported pages do that.

const hash = (s) => { let n = 5381; for (let i = 0; i < s.length; i++) n = (n * 33 ^ s.charCodeAt(i)) >>> 0; return n.toString(36); };
const num = (n) => String(Math.round(n * 1e4) / 1e4);

/// Every set of keyframes a kit's layers use: name → [[offset, declarations]].
export const made = new Map();
/// Names `frames` by what they do, so the same motion is kept once.
export function make(name, frames) {
  const id = `${name.replace(/[^\w-]/g, '') || 'motion'}-${hash(JSON.stringify(frames))}`;
  made.set(id, frames);
  return id;
}

/// The `@keyframes` in `css`, as written.
export function keyframesIn(css, into = new Map()) {
  const source = css.replace(/\/\*[\s\S]*?\*\//g, '');
  const body = (at) => { let depth = 1, end = at; while (end < source.length && depth) { if (source[end] === '{') depth++; else if (source[end] === '}') depth--; end++; } return [source.slice(at, end - 1), end]; };
  for (const m of source.matchAll(/@keyframes\s+["']?([\w-]+)["']?\s*\{/g)) {
    const [inner] = body(m.index + m[0].length), frames = [];
    for (const f of inner.matchAll(/([^{};]+)\{([^{}]*)\}/g)) {
      const decls = f[2].split(/;(?![^(]*\))/).map((d) => [d.slice(0, d.indexOf(':')).trim(), d.slice(d.indexOf(':') + 1).trim()]).filter(([k, v]) => k && v);
      frames.push([f[1].trim().replace(/\s+/g, ' '), decls]);
    }
    if (frames.length) into.set(m[1], frames);
  }
  return into;
}

/// Writes the values one property takes the same way, since `0` and `-100%`, or `0` and a
/// `calc()`, only mix once both have the same units.
export function align(values) {
  const parts = values.map((v) => v.split(/(calc\([^()]*\)|(?<![\w#.-])-?(?:\d+\.?\d*|\.\d+)(?:[a-z]+|%)?(?![\w.]))/));
  if (parts.some((p) => p.length !== parts[0].length || p.some((x, i) => !(i % 2) && x !== parts[0][i]))) return values;
  for (let i = 1; i < parts[0].length; i += 2) {
    const all = parts.map((p) => p[i]), sum = all.some((x) => x.startsWith('calc('));
    const unit = all.map((x) => /[a-z%]+$/.exec(x)?.[0]).find(Boolean);
    parts.forEach((p) => {
      const zero = /^-?0*\.?0*$/.test(p[i]);
      if (sum && !p[i].startsWith('calc(')) { const m = /^(-?[\d.]+)(%|px)?$/.exec(p[i]); if (m) p[i] = m[2] === '%' ? `calc(${m[1]}% - 0px)` : `calc(0% - ${num(-m[1])}px)`; }
      else if (sum) p[i] = p[i].replace(/^calc\((-?[\d.]+%) \+ (-?)([\d.]+px)\)$/, (_, a, s, b) => `calc(${a} - ${s ? '' : '-'}${b})`);
      else if (zero && unit) p[i] = `0${unit}`;
    });
  }
  return parts.map((p) => p.join(''));
}

// ---- The `motion` package ------------------------------------------------------------------

const REST = { x: 0, y: 0, rotate: 0, rotateZ: 0, skewX: 0, skewY: 0, scale: 1, scaleX: 1, scaleY: 1, opacity: 1 };
const MOVES = ['x', 'y', 'rotate', 'rotateZ', 'skewX', 'skewY', 'scale', 'scaleX', 'scaleY'];
const EASE = {
  linear: 'linear', easeIn: 'ease-in', easeOut: 'ease-out', easeInOut: 'ease-in-out',
  circIn: 'cubic-bezier(0, 0.65, 0.55, 1)', circOut: 'cubic-bezier(0.55, 0, 1, 0.45)', circInOut: 'cubic-bezier(0.85, 0, 0.15, 1)',
  backIn: 'cubic-bezier(0.31, 0.01, 0.66, -0.59)', backOut: 'cubic-bezier(0.33, 1.53, 0.69, 0.99)', backInOut: 'cubic-bezier(0.68, -0.6, 0.32, 1.6)', anticipate: 'cubic-bezier(0.68, -0.6, 0.32, 1.6)',
};
const kebab = (k) => k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
const plain = (k) => /^[a-z][A-Za-z]*$/.test(k) && !/^(z|perspective|rotateX|rotateY|path(Length|Offset|Spacing)|origin[XYZ]|offsetDistance|transition|transitionEnd|d|points|x1|x2|y1|y2|cx|cy|r|viewBox)$/.test(k);
const read = (v) => (v?.get ? v.get() : v);
const unit = (k, v) => (typeof v !== 'number' ? String(v) : /^(x|y)$/.test(k) ? `${num(v)}px` : /^(rotate|skew)/.test(k) ? `${num(v)}deg` : /^(scale|opacity|zIndex|flex|fillOpacity|strokeOpacity|lineHeight|fontWeight|order)/.test(k) ? num(v) : v === 0 ? '0px' : `${num(v)}px`);

/// One look `motion` describes, as declarations.
export function look(props) {
  const out = {}, moves = MOVES.filter((k) => props[k] !== undefined);
  if (moves.length) out.transform = moves.map((k) => `${{ x: 'translateX', y: 'translateY', rotateZ: 'rotate' }[k] ?? k}(${unit(k, read(props[k]))})`).join(' ');
  for (const [k, raw] of Object.entries(props)) {
    const v = read(raw);
    if (k in out || MOVES.includes(k) || !plain(k) || !/^(string|number)$/.test(typeof v)) continue;
    out[kebab(k)] = unit(k, v);
  }
  return out;
}

export function timing(t = {}, moves = false) {
  const spring = t.type === 'spring' || (!t.type && moves && t.duration === undefined && t.ease === undefined);
  let duration = t.duration ?? t.visualDuration, ease = Array.isArray(t.ease) && typeof t.ease[0] === 'number' ? `cubic-bezier(${t.ease.map(num).join(', ')})` : EASE[Array.isArray(t.ease) ? t.ease[0] : t.ease] ?? 'ease-in-out';
  if (spring) {
    // A spring as the curve nearest to it: how long it takes to rest, and whether it overshoots.
    const k = t.stiffness ?? 100, c = t.damping ?? 10, m = t.mass ?? 1;
    const sway = t.bounce !== undefined ? 1 - t.bounce : c / (2 * Math.sqrt(k * m));
    duration ??= Math.min(2, Math.max(0.15, 4 / (Math.max(sway, 0.1) * Math.sqrt(k / m))));
    ease = sway < 0.7 ? 'cubic-bezier(0.34, 1.56, 0.64, 1)' : 'cubic-bezier(0.22, 1, 0.36, 1)';
  }
  return { duration: duration ?? 0.3, ease, delay: typeof t.delay === 'number' ? t.delay : 0 };
}

/// The CSS animation from `initial` to `animate`, or null when nothing moves.
export function animation(initial, animate, t = {}, late = 0) {
  const from = initial && typeof initial === 'object' ? initial : {};
  const tracks = {};
  for (const [k, raw] of Object.entries(animate)) {
    if (!MOVES.includes(k) && !plain(k)) continue;
    const many = Array.isArray(raw), start = read(from[k]) ?? REST[k];
    const values = (many ? raw : [start, raw]).map((v) => read(v === null ? start : v));
    if (values.slice(1).some((v) => !/^(string|number)$/.test(typeof v)) || new Set(values.map(String)).size < 2) continue;
    const times = many && (t[k]?.times ?? t.times)?.length === values.length ? (t[k]?.times ?? t.times) : values.map((_, i) => i / (values.length - 1));
    tracks[k] = values.map((v, i) => [times[i], v]);
  }
  const keys = Object.keys(tracks);
  if (!keys.length) return null;
  const moves = keys.filter((k) => MOVES.includes(k)), own = t[keys[0]] && typeof t[keys[0]] === 'object' ? { ...t, ...t[keys[0]] } : t;
  const { duration, ease, delay } = timing(own, moves.length > 0);
  if (!(duration > 0)) return null;
  // `transform` is one property, so each of its frames says where every part of it is.
  const at = (track, p) => {
    const i = Math.max(0, track.findLastIndex(([o]) => o <= p)), a = track[i], b = track[i + 1];
    if (!b || a[0] === p) return a[1];
    const share = (p - a[0]) / (b[0] - a[0]);
    return typeof a[1] === 'number' && typeof b[1] === 'number' ? a[1] + (b[1] - a[1]) * share : share < 0.5 ? a[1] : b[1];
  };
  const wait = own.repeat && own.repeatDelay > 0 ? own.repeatDelay : 0, whole = duration + wait;
  const steps = new Map();
  const put = (p, decls) => steps.set(p, { ...steps.get(p), ...decls });
  for (const p of new Set(moves.flatMap((k) => tracks[k].map(([o]) => o)))) put(p, look(Object.fromEntries(moves.map((k) => [k, at(tracks[k], p)]))));
  for (const k of keys) if (!moves.includes(k)) for (const [p, v] of tracks[k]) if (v !== undefined) put(p, look({ [k]: v }));
  if (wait) put(1 + wait / duration, steps.get(1));
  const frames = [...steps].sort((a, b) => a[0] - b[0]).map(([p, d]) => [`${num((p * duration * 100) / whole)}%`, d]);
  for (const k of new Set(frames.flatMap(([, d]) => Object.keys(d)))) {
    const has = frames.filter(([, d]) => k in d);
    align(has.map(([, d]) => d[k])).forEach((v, i) => { has[i][1][k] = v; });
  }
  const repeat = own.repeat === Infinity ? ' infinite' : own.repeat > 0 ? ` ${own.repeat + 1}` : '';
  const turn = own.repeat && /^(reverse|mirror)$/.test(own.repeatType ?? '') ? ' alternate' : '';
  return `${make('motion', frames)} ${num(whole)}s ${ease} ${num(delay + late)}s${repeat}${turn} both`;
}
