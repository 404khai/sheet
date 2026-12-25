// Turns the Tailwind classes on a rendered tree into the plain declarations each element ends
// up with, plus the few rules that wait for a state such as :hover.

import { __unstable__loadDesignSystem as loadDesignSystem } from 'tailwindcss';
import theme from 'tailwindcss/theme.css';
import shadcn from 'shadcn/tailwind.css';
import animate from './node_modules/tw-animate-css/dist/tw-animate.css';
import { align, keyframesIn, made, make } from './motion.js';
import { describe, index, matches, specificity, split } from './select.js';

const COLORS = ['background', 'foreground', 'card', 'card-foreground', 'popover', 'popover-foreground', 'primary', 'primary-foreground', 'secondary', 'secondary-foreground', 'muted', 'muted-foreground', 'accent', 'accent-foreground', 'destructive', 'destructive-foreground', 'border', 'input', 'ring', 'chart-1', 'chart-2', 'chart-3', 'chart-4', 'chart-5', 'sidebar', 'sidebar-foreground', 'sidebar-primary', 'sidebar-primary-foreground', 'sidebar-accent', 'sidebar-accent-foreground', 'sidebar-border', 'sidebar-ring'];

const block = (o) => Object.entries(o).map(([k, v]) => (v && typeof v === 'object' ? `${k}{${block(v)}}` : `${k}:${v};`)).join('');

/// Tailwind with shadcn's theme, then what the kit adds: theme entries, utilities, variants.
export async function designSystem({ vars = {}, css = [], sheets = [] }) {
  const names = new Set(COLORS);
  for (const [k, v] of Object.entries({ ...vars.light, ...vars.dark })) if (!/radius|font|spacing|shadow|tracking|leading/.test(k) && /^(#|oklch|hsl|rgb|var\(--(?!font)|color-mix|lab|lch|[a-z]+$|[\d.]+ [\d.]+% [\d.]+%)/.test(String(v).trim())) names.add(k);
  let source = `${theme}\n@custom-variant dark (&:is([data-theme="dark"] *));\n${animate}\n${shadcn}\n@theme inline{${[...names].map((n) => `--color-${n}:var(--${n});`).join('')}--radius-sm:calc(var(--radius) - 4px);--radius-md:calc(var(--radius) - 2px);--radius-lg:var(--radius);--radius-xl:calc(var(--radius) + 4px);--radius-2xl:calc(var(--radius) + 8px);--radius-3xl:calc(var(--radius) + 12px);--radius-4xl:calc(var(--radius) + 16px);}`;
  const extra = [];
  const own = Object.entries(vars.theme ?? {}).filter(([k]) => !(names.has(k.replace(/^color-/, '')) && k.startsWith('color-') === false && COLORS.includes(k)));
  if (own.length) extra.push(`@theme inline{${own.map(([k, v]) => `--${k}:${v};`).join('')}}`);
  for (const o of css) for (const [k, v] of Object.entries(o ?? {})) {
    if (/^@(utility|custom-variant|theme|keyframes)/.test(k)) extra.push(v && typeof v === 'object' && Object.keys(v).length ? `${k}{${block(v)}}` : `${k};`);
    else if (/^@layer (components|utilities)/.test(k)) extra.push(...classes(block(v)));
  }
  for (const s of sheets) extra.push(...classes(s));
  // One bad addition must not cost the whole kit, so a set that fails is halved to find it.
  let system = null;
  const add = async (list) => {
    if (!list.length) return;
    const more = `${source}\n${list.join('\n')}`;
    try { system = await loadDesignSystem(more); source = more; } catch {
      if (list.length === 1) return;
      const half = list.length >> 1;
      await add(list.slice(0, half)); await add(list.slice(half));
    }
  };
  await add(extra);
  const frames = keyframesIn([theme, animate, shadcn, ...sheets, ...extra].join('\n'));
  for (const o of css) keyframesIn(block(o ?? {}), frames);
  return new Styles(system ?? await loadDesignSystem(source), frames);
}

/// The plain class rules of a stylesheet, also those in a layer, as utilities.
function classes(source) {
  const css = source.replace(/\/\*[\s\S]*?\*\//g, ''), out = [];
  for (let from = 0, at; (at = css.indexOf('{', from)) >= 0;) {
    let depth = 1, end = at + 1;
    while (end < css.length && depth) { if (css[end] === '{') depth++; else if (css[end] === '}') depth--; end++; }
    const name = css.slice(from, at).split(';').pop().trim(), body = css.slice(at + 1, end - 1);
    if (/^@layer\b/.test(name)) out.push(...classes(body));
    else if (/^\.[a-z][\w-]*$/.test(name) && !body.includes('{')) out.push(`@utility ${name.slice(1)}{${body}}`);
    from = end;
  }
  return out;
}

const SIDES = ['top', 'right', 'bottom', 'left'];
const CORNERS = ['top-left', 'top-right', 'bottom-right', 'bottom-left'];
const four = (v) => { const p = split(v.trim(), ' ').filter(Boolean); return [p[0], p[1] ?? p[0], p[2] ?? p[0], p[3] ?? p[1] ?? p[0]]; };

/// Logical properties and shorthands as the physical longhands they set, so two classes that
/// touch the same side settle there.
function expand(k, v) {
  let m;
  if ((m = /^(padding|margin)$/.exec(k)) || (m = /^(inset)$/.exec(k))) { const f = four(v); return SIDES.map((s, i) => [k === 'inset' ? s : `${k}-${s}`, f[i]]); }
  if ((m = /^border-(width|color|style)$/.exec(k))) { const f = four(v); return SIDES.map((s, i) => [`border-${s}-${m[1]}`, f[i]]); }
  if (k === 'border-radius' && !v.includes('/')) { const f = four(v); return CORNERS.map((c, i) => [`border-${c}-radius`, f[i]]); }
  if ((m = /^(padding|margin|inset)-(inline|block)(-start|-end)?$/.exec(k))) {
    const p = split(v.trim(), ' ').filter(Boolean), [a, b] = m[2] === 'inline' ? ['left', 'right'] : ['top', 'bottom'];
    const n = (s) => (m[1] === 'inset' ? s : `${m[1]}-${s}`);
    return m[3] ? [[n(m[3] === '-start' ? a : b), v]] : [[n(a), p[0]], [n(b), p[1] ?? p[0]]];
  }
  if ((m = /^border-(inline|block)(-start|-end)?-(width|color|style)$/.exec(k))) {
    const [a, b] = m[1] === 'inline' ? ['left', 'right'] : ['top', 'bottom'];
    return (m[2] ? [m[2] === '-start' ? a : b] : [a, b]).map((s) => [`border-${s}-${m[3]}`, v]);
  }
  if ((m = /^border-(start|end)-(start|end)-radius$/.exec(k))) return [[`border-${m[1] === 'start' ? 'top' : 'bottom'}-${m[2] === 'start' ? 'left' : 'right'}-radius`, v]];
  if (k === 'gap') { const p = split(v.trim(), ' ').filter(Boolean); return [['row-gap', p[0]], ['column-gap', p[1] ?? p[0]]]; }
  if (k === 'overflow') { const p = v.trim().split(' '); return [['overflow-x', p[0]], ['overflow-y', p[1] ?? p[0]]]; }
  if (k === 'outline' && v === 'none') return [['outline-style', 'none']];
  return [[k, v]];
}

/// The shortest way to write a set of longhands.
export function collapse(map) {
  const out = { ...map };
  const join = (names, to) => {
    const v = names.map((n) => out[n]);
    if (v.some((x) => x === undefined) || (new Set(v.map((x) => x.endsWith('!important'))).size > 1)) return;
    const mark = v[0].endsWith('!important') ? ' !important' : '';
    const p = v.map((x) => x.replace(/\s*!important$/, ''));
    names.forEach((n) => delete out[n]);
    out[to] = (p[0] === p[2] && p[1] === p[3] ? (p[0] === p[1] ? p[0] : `${p[0]} ${p[1]}`) : p.join(' ')) + mark;
  };
  for (const p of ['padding', 'margin']) join(SIDES.map((s) => `${p}-${s}`), p);
  for (const p of ['width', 'style', 'color']) join(SIDES.map((s) => `border-${s}-${p}`), `border-${p}`);
  join(CORNERS.map((c) => `border-${c}-radius`), 'border-radius');
  if (out['row-gap'] !== undefined && out['row-gap'] === out['column-gap']) { out.gap = out['row-gap']; delete out['row-gap']; delete out['column-gap']; }
  if (out['overflow-x'] !== undefined && out['overflow-x'] === out['overflow-y']) { out.overflow = out['overflow-x']; delete out['overflow-x']; delete out['overflow-y']; }
  return out;
}

const num = (n) => String(Math.round(n * 1e4) / 1e4);

/// Works out `calc()` in pixels and plain numbers; anything else stays as written.
function calc(source) {
  const s = source; let i = 0;
  const ws = () => { while (s[i] === ' ') i++; };
  const atom = () => {
    ws();
    if (s.startsWith('calc(', i)) { i += 5; const v = sum(); ws(); if (s[i++] !== ')') throw 0; return v; }
    if (s[i] === '(') { i++; const v = sum(); ws(); if (s[i++] !== ')') throw 0; return v; }
    const m = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?|infinity)(px|%|ms|s|deg)?(?![\w])/.exec(s.slice(i));
    if (!m) throw 0;
    i += m[0].length;
    return [m[1] === 'infinity' ? Infinity : +m[1], m[2] ?? ''];
  };
  const product = () => {
    let a = atom();
    for (;;) {
      ws();
      const op = s[i];
      if (op !== '*' && op !== '/') return a;
      i++;
      const b = atom();
      if (op === '*') { if (a[1] && b[1]) throw 0; a = [a[0] * b[0], a[1] || b[1]]; }
      else { if (b[1]) throw 0; a = [a[0] / b[0], a[1]]; }
    }
  };
  const sum = () => {
    let a = product();
    for (;;) {
      ws();
      const op = s[i];
      if ((op !== '+' && op !== '-') || s[i + 1] !== ' ') return a;
      i++;
      const b = product();
      if (a[1] !== b[1]) throw 0;
      a = [op === '+' ? a[0] + b[0] : a[0] - b[0], a[1]];
    }
  };
  const v = sum(); ws();
  if (i !== s.length) throw 0;
  return (v[0] === Infinity ? '9999' : num(v[0])) + v[1];
}

/// Replaces the innermost `name(...)` calls through `f` until nothing changes.
function calls(value, name, f) {
  for (let from = 0; ;) {
    const at = value.indexOf(`${name}(`, from);
    if (at < 0) return value;
    if (/[\w-]/.test(value[at - 1] ?? '')) { from = at + 1; continue; }
    let d = 1, e = at + name.length + 1;
    while (e < value.length && d) { if (value[e] === '(') d++; else if (value[e] === ')') d--; e++; }
    const next = f(value.slice(at + name.length + 1, e - 1), value.slice(at, e));
    if (next === null) { from = at + 1; continue; }
    value = value.slice(0, at) + next + value.slice(e);
  }
}

/// The longest value worth keeping: variables that multiply each other stop here.
const LONGEST = 20_000;
const KEEP = /^(group|peer)(\/|$)/;
export const keepClass = (c) => KEEP.test(c);

export class Styles {
  constructor(system, frames = new Map()) {
    this.system = system;
    this.frames = frames;
    this.initial = {};
    this.rules = new Map();
    this.ranked = new Set();
    this.width = 1280;
  }

  /// `names`: the kit's own custom properties, which stay as `var()`.
  use({ names, locals = {}, width = 1280 }) { this.names = names; this.locals = locals; this.width = width; }

  /// Starts a component. Its classes are ordered among themselves, not against the whole kit's.
  begin() { this.ranked = new Set(); }

  load(classes) {
    const asked = [...new Set(classes)].filter((c) => !KEEP.test(c));
    const fresh = asked.filter((c) => !this.rules.has(c));
    if (fresh.length) this.system.candidatesToAst(fresh).forEach((ast, i) => {
      const rules = [];
      const self = '.' + escape(fresh[i]);
      const walk = (nodes, selector, media) => {
        const decls = [];
        for (const n of nodes) {
          if (n.kind === 'declaration') { if (n.value != null) decls.push([n.property, n.value, n.important]); }
          else if (n.kind === 'rule') walk(n.nodes, selector === null ? n.selector.split(self).join('&') : split(n.selector, ',').map((s) => (s.includes('&') ? s.replaceAll('&', selector) : `${selector} ${s}`)).join(','), media);
          else if (n.kind === 'at-rule') {
            if (n.name === '@property') { const v = n.nodes.find((d) => d.property === 'initial-value'); this.initial[n.params] ??= v?.value ?? null; }
            else if (n.name === '@media' || n.name === '@container') walk(n.nodes, selector, [...media, [n.name, n.params]]);
            else if (n.name === '@supports' || n.name === '@layer') walk(n.nodes, selector, media);
          } else if (n.nodes) walk(n.nodes, selector, media);
        }
        if (decls.length && selector) rules.push({ selector, media, decls });
      };
      walk(ast, null, []);
      this.rules.set(fresh[i], { order: 0n, rules });
    });
    if (asked.every((c) => this.ranked.has(c))) return;
    // The order only compares classes asked about together, so a new class places them all again.
    for (const c of asked) this.ranked.add(c);
    for (const [c, order] of this.system.getClassOrder([...this.ranked])) this.rules.get(c).order = order ?? 0n;
  }

  /// Media and container queries, settled for the width the layers go into.
  holds([kind, query]) {
    if (kind === '@container') { const m = /width\s*>=\s*([\d.]+)rem/.exec(query); return m ? m[1] * 16 <= Math.min(this.width, 448) : /width\s*</.test(query); }
    return split(query, ',').some((q) => q.split(/\s+and\s+/).every((part) => {
      const p = part.trim();
      let m;
      if ((m = /^\((?:min-)?width\s*(?:>=|:)\s*([\d.]+)(rem|px|em)\)$/.exec(p))) return m[1] * (m[2] === 'px' ? 1 : 16) <= this.width;
      if ((m = /^\((max-width\s*:|width\s*<=?)\s*([\d.]+)(rem|px|em)\)$/.exec(p))) { const edge = m[2] * (m[3] === 'px' ? 1 : 16); return /<$/.test(m[1]) ? this.width < edge : this.width <= edge; }
      return /^(\(hover: ?hover\)|\(pointer: ?fine\)|screen|all|\(prefers-reduced-motion: ?no-preference\)|\(orientation: ?landscape\)|not print)$/.test(p);
    }));
  }

  /// `text` with its variables read, or null when one of them has no value. `inside` names the
  /// variables being read, so one that comes back to itself has none and its fallback counts.
  vars(text, env, inside) {
    let out = '', from = 0;
    for (;;) {
      const at = text.indexOf('var(', from);
      if (at < 0) { out += text.slice(from); return out.length > LONGEST ? null : out; }
      if (/[\w-]/.test(text[at - 1] ?? '')) { out += text.slice(from, at + 4); from = at + 4; continue; }
      let depth = 1, end = at + 4;
      while (end < text.length && depth) { if (text[end] === '(') depth++; else if (text[end] === ')') depth--; end++; }
      const v = this.variable(text.slice(at + 4, end - 1), env, inside);
      if (v === null) return null;
      out += text.slice(from, at) + v;
      if (out.length > LONGEST) return null;
      from = end;
    }
  }

  variable(body, env, inside) {
    const cut = body.indexOf(','), key = (cut < 0 ? body : body.slice(0, cut)).trim();
    const fallback = () => (cut < 0 ? null : this.vars(body.slice(cut + 1).trim(), env, inside));
    if (inside.includes(key)) return fallback();
    const own = env[key] ?? this.locals[key];
    let known = own;
    if (own === undefined || own === null) {
      if (key.startsWith('--tw-') || key in this.initial) known = this.initial[key];
      else if (this.names.has(key.slice(2))) {
        const spare = cut < 0 ? null : fallback();
        return spare === null ? `var(${key})` : `var(${key}, ${spare})`;
      } else known = this.system.resolveThemeValue?.(key) ?? this.system.theme.get([key]);
      if (known === `var(${body})`) known = null;
    }
    return (known == null ? null : this.vars(String(known), env, [...inside, key])) ?? fallback();
  }

  value(raw, env) {
    let v = this.vars(raw, env, []);
    if (v === null) return null;
    v = calls(v, '--alpha', (b) => { const [c, a] = split(b, '/'); return `color-mix(in oklab, ${c.trim()} ${a.trim()}, transparent)`; });
    v = v.replace(/oklab\(from rgb\((\d+ \d+ \d+)[^)]*\) l a b \/ ([^)]+)\)/g, 'rgb($1 / $2)');
    v = calls(v, '--spacing', (b) => `calc(4px * ${b})`);
    v = v.replace(/(^|[\s(,*/+-])(-?(?:\d+\.?\d*|\.\d+))rem\b/g, (_, a, n) => `${a}${num(n * 16)}px`);
    v = calls(v, 'calc', (_, whole) => { try { return calc(whole); } catch { return null; } });
    v = calls(v, 'color-mix', (b) => { const m = /^in oklab, (.+) 100%, transparent$/.exec(b.trim()); return m ? m[1] : null; });
    return v.replace(/\s+/g, ' ').trim();
  }

  settle(decls, env) {
    const out = {};
    for (const [k, raw, important, inline] of decls) {
      if (k.startsWith('--')) continue;
      if (!inline && /^(-webkit-|-moz-|-ms-)/.test(k) && !/^-webkit-(line-clamp|box-orient|background-clip|text-fill-color)/.test(k)) continue;
      if (!inline && /^(will-change|container-type|container-name|field-sizing|transform-style|backface-visibility|scrollbar-|touch-action|contain|isolation|interpolate-size|user-select|scroll-)/.test(k)) continue;
      let v = this.value(raw, env);
      if (v === null || v === '') continue;
      if (k === 'box-shadow') { v = split(v, ',').map((s) => s.trim()).filter((s) => s && !/^(inset )?0 0 (0 0 )?(#0000|transparent)$|^(inset )?0 0 0 0(px)? /.test(s)).join(', ') || 'none'; }
      if (k === 'animation') v = this.animation(v, env);
      else if (k === 'animation-name' && v !== 'none') continue;
      if (k === 'opacity' && v.endsWith('%')) v = num(parseFloat(v) / 100);
      if (/^(transform|filter|backdrop-filter)$/.test(k) && !v) continue;
      if (k === 'translate') v = v.replace(/ 0$/, ' 0px').replace(/^0 /, '0px ');
      for (const [p, x] of expand(k, v)) { delete out[p]; out[p] = important ? `${x} !important` : x; }
    }
    return out;
  }

  /// An `animation` with its keyframes settled for this element, whose variables say how far
  /// it moves. One whose keyframes nobody wrote is left out.
  animation(value, env) {
    const kept = split(value, ',').flatMap((one) => {
      const parts = split(one.trim(), ' ').filter(Boolean);
      const at = parts.findIndex((w) => made.has(w) || this.frames.has(w));
      if (at < 0) return [];
      if (made.has(parts[at])) return [parts.join(' ')];
      const frames = this.frames.get(parts[at]).map(([offset, decls]) => {
        const out = {};
        for (const [k, raw] of decls) {
          if (k.startsWith('--')) continue;
          let v = this.value(raw.replace(/\s*!important$/, ''), { ...env, ...Object.fromEntries(decls.filter(([n]) => n.startsWith('--'))) });
          // How tall a panel opens is measured when it does.
          if (v === null && /^(height|width)$/.test(k)) v = 'auto';
          if (!v) continue;
          if (k === 'transform') v = v.replace(/translate3d\(([^,()]+|[^,]*calc\([^()]*\)), *([^,()]+|calc\([^()]*\)), *[^,()]+\)/g, 'translate($1, $2)').replace(/scale3d\(([^,()]+), *([^,()]+), *[^,()]+\)/g, 'scale($1, $2)');
          if (k === 'transform' && decls.length && /^translate\(.*\) scale\(.*\) rotate\([^)]*\)$/.test(v) && this.frames.get(parts[at]).length === 1) v = v.replace(/translate\(0(px)?, 0(px)?\) ?|scale\(1, 1\) ?| ?rotate\(0(deg)?\)/g, '').trim();
          if (k === 'opacity' && v.endsWith('%')) v = num(parseFloat(v) / 100);
          if (v) out[k] = v;
        }
        return [offset, out];
      });
      for (const k of new Set(frames.flatMap(([, d]) => Object.keys(d)))) {
        const has = frames.filter(([, d]) => k in d);
        align(has.map(([, d]) => d[k])).forEach((v, i) => { has[i][1][k] = v; });
        // What stays as it was all along is not part of the motion.
        if (has.every(([, d]) => d[k] === { opacity: '1', filter: 'blur(0)' }[k])) for (const [, d] of has) delete d[k];
      }
      if (frames.every(([, d]) => !Object.keys(d).length)) return [];
      parts[at] = make(parts[at], frames);
      // Only what differs from CSS's own start values is worth reading.
      const times = parts.filter((w) => /^[\d.]+m?s$/.test(w));
      return [parts.filter((w) => !/^(normal|none|1)$/.test(w) && !(/^0m?s$/.test(w) && w === times[1])).join(' ')];
    });
    return kept.join(', ') || 'none';
  }

  /// Sets `base` and `states` on every element of `roots`. A state is `{ selector, decls }`,
  /// where `&` in the selector is the element. `live` elements are owned by someone else, so
  /// a rule reaching them is returned as `reach` on the element that has the class.
  apply(roots, { live = () => false, dark = true } = {}) {
    const list = [];
    const walk = (e) => { list.push(e); index(e); e.$elements.forEach(walk); };
    const inside = (e) => e.$elements.flatMap((c) => [c, ...inside(c)]);
    roots.forEach((r) => typeof r !== 'string' && walk(r));
    this.load(list.flatMap((e) => e.classes));
    const marks = [];
    const got = new Map(list.map((e) => [e, { plain: [], states: new Map() }]));
    const still = { dynamic: () => false };
    for (const e of list) {
      e.reach = [];
      for (const c of e.classes) {
        const entry = this.rules.get(c);
        for (const r of entry?.rules ?? []) {
          if (!r.media.every((m) => this.holds(m))) continue;
          const info = (r.info ??= { ...describe(r.selector), weight: specificity(r.selector), dark: r.selector.includes('[data-theme="dark"]') });
          if (info.element) continue;
          const darkOnly = info.dark;
          if (darkOnly && !dark) continue;
          const selector = darkOnly ? r.selector.replace(/:(?:is|where)\(\[data-theme="dark"\] \*\)/g, '') : r.selector;
          if (darkOnly && selector.includes('data-theme')) continue;
          const rule = { decls: r.decls, weight: info.weight, order: entry.order };
          // Others may wait for this element's state, so they need a name for it.
          const mark = !info.subject && info.states.length ? `group/on-${hash(c)}` : null;
          if (mark && !e.classes.includes(mark)) marks.push([e, mark]);
          const targets = info.subject ? [e] : info.beside ? list.filter((x) => x !== e) : inside(e);
          for (const x of targets) {
            const o = { self: e };
            if (!info.states.length || matches(selector, x, { ...o, ...still })) {
              if (info.states.length || matches(selector, x, { ...o, ...still })) {
                if (!info.subject && live(x)) continue;
                if (darkOnly) push(got.get(x).states, '[data-theme="dark"] &', rule); else got.get(x).plain.push(rule);
              }
              continue;
            }
            for (const on of this.waits(selector, x, e, info.states, mark)) push(got.get(x).states, (darkOnly ? '[data-theme="dark"] ' : '') + on, rule);
          }
          if (!info.subject && !info.states.length && !darkOnly && e.holdsLive) e.reach.push({ selector, rule });
        }
      }
    }
    for (const [e, mark] of marks) if (!e.classes.includes(mark)) e.classes.push(mark);
    const byOrder = (a, b) => a.weight - b.weight || (a.order < b.order ? -1 : a.order > b.order ? 1 : 0);
    for (const e of list) {
      const { plain, states } = got.get(e);
      // Importance is each declaration's own; inline styles sit between the two kinds.
      const settle = (rules, from, inline = {}) => {
        const all = rules.sort(byOrder).flatMap((r) => r.decls);
        const decls = [...all.filter((d) => !d[2]), ...Object.entries(inline).map(([k, v]) => [k, v, false, true]), ...all.filter((d) => d[2])];
        const env = { ...from };
        for (const [k, v] of decls) if (k.startsWith('--')) env[k] = v;
        return [this.settle(decls, env), env];
      };
      const [base, env] = settle(plain, e.parent?.env ?? {}, e.style);
      const passed = {};
      for (const [k, v] of Object.entries(env)) if (!k.startsWith('--tw-')) passed[k] = v;
      e.env = passed;
      e.base = this.reset(e, base);
      if (e.svg) for (const k of ['fill', 'stroke', 'stop-color']) if (/var\(/.test(e.attrs[k] ?? '')) {
        const x = this.value(e.attrs[k], env);
        if (x && !/var\(/.test(x)) e.attrs[k] = x; else { delete e.attrs[k]; if (x) e.base[k] ??= x; }
      }
      e.states = [];
      for (const [selector, rules] of states) {
        const [decls] = settle(rules, env);
        for (const k of Object.keys(decls)) if (decls[k] === e.base[k]) delete decls[k];
        if (Object.keys(decls).length) e.states.push({ selector, decls });
      }
      e.reach = e.reach.map(({ selector, rule }) => ({ selector, decls: settle([rule], {})[0] })).filter((r) => Object.keys(r.decls).length);
    }
  }

  /// `apply`, then again with every control the other way round, so that each element also has
  /// the rules for the state it is not drawn in.
  both(roots) {
    this.apply(roots);
    const list = [];
    const walk = (e) => { list.push(e); e.$elements.forEach(walk); };
    roots.forEach(walk);
    // A display of its own would keep a hidden layer in sight.
    for (const e of list) if (e.panel || 'cmdk-item' in e.attrs || 'cmdk-group' in e.attrs) e.states.push({ selector: '&[hidden]', decls: { display: 'none' } });
    for (const { turn, test } of TURNS) {
      const turned = new Map();
      for (const e of list) { const next = e.panel ? null : turn(e.attrs); if (next) turned.set(e, next); }
      if (!turned.size) continue;
      const kept = list.map((e) => ({ attrs: { ...e.attrs }, base: e.base, states: e.states, reach: e.reach, env: e.env }));
      for (const [e, next] of turned) e.attrs = next;
      this.apply(roots);
      const other = list.map((e) => ({ base: e.base, states: e.states }));
      list.forEach((e, i) => Object.assign(e, kept[i]));
      list.forEach((e, i) => {
        let owner = e;
        while (owner && !turned.has(owner)) owner = owner.parent;
        if (!owner) return;
        const then = other[i], on = test(turned.get(owner));
        const base = {}, dark = {};
        for (const k of new Set([...Object.keys(e.base), ...Object.keys(then.base)])) if (e.base[k] !== then.base[k]) base[k] = then.base[k] ?? unset(k);
        const at = (x) => x.states.find((s) => s.selector === DARK)?.decls ?? {}, was = at(e), now = at(then);
        for (const k of new Set([...Object.keys(was), ...Object.keys(now)])) {
          const value = now[k] ?? then.base[k] ?? unset(k);
          if (k in base ? value !== base[k] || k in was : value !== (was[k] ?? e.base[k])) dark[k] = value;
        }
        if (!Object.keys(base).length && !Object.keys(dark).length) return;
        let self = `&${on}`;
        if (owner !== e) {
          const mark = `group/st-${(owner.attrs['data-slot'] ?? owner.attrs.role ?? owner.tag).replace(/[^\w-]/g, '')}`;
          if (!owner.classes.includes(mark)) owner.classes.push(mark);
          self = `.${escape(mark)}${on} &`;
        }
        e.states = [...e.states];
        if (Object.keys(base).length) e.states.push({ selector: self, decls: base });
        if (Object.keys(dark).length) e.states.push({ selector: `[data-theme="dark"] ${self}`, decls: dark });
      });
    }
    this.passages(roots, list.filter((e) => e.panel && e.attrs['data-state'] === 'open'));
    for (const e of list) {
      if (e.moves) {
        if (e.moves.hover) e.states.push({ selector: '&:hover', decls: e.moves.hover });
        if (e.moves.tap) e.states.push({ selector: '&:active', decls: e.moves.tap });
      }
      const used = new Set([e.base, ...e.states.map((s) => s.decls)].flatMap((d) => (d.animation ?? '').match(/[\w-]+/g) ?? []).filter((w) => made.has(w)));
      if ([...used].some((name) => made.get(name).some(([, d]) => d.height === 'auto' || d.width === 'auto'))) e.base['interpolate-size'] = 'allow-keywords';
      for (const name of used) for (const [offset, decls] of made.get(name)) e.states.push({ selector: `@keyframes ${name} ${offset}`, decls });
    }
  }

  /// How what opens comes and goes: the animation of its closed state, or the transition from
  /// and to the looks Base UI gives it for a moment, as keyframes.
  passages(roots, panels) {
    if (!panels.length) return;
    const list = [];
    const walk = (e) => { list.push(e); e.$elements.forEach(walk); };
    roots.forEach(walk);
    const seen = (change) => {
      const kept = list.map((e) => ({ attrs: e.attrs, base: e.base, states: e.states, reach: e.reach, env: e.env, whole: e.whole }));
      for (const e of panels) e.attrs = change(e.attrs);
      this.apply(roots);
      const out = panels.map((e) => e.whole);
      list.forEach((e, i) => Object.assign(e, kept[i]));
      return out;
    };
    const closed = ({ 'data-open': _, ...attrs }) => ({ ...attrs, 'data-state': 'closed', 'data-closed': '' });
    const starts = seen((attrs) => ({ ...attrs, 'data-starting-style': '' }));
    const ends = seen((attrs) => ({ ...closed(attrs), 'data-ending-style': '' }));
    panels.forEach((e, i) => {
      const was = e.whole;
      const moved = (now, end) => {
        const over = parseFloat(was['transition-duration'] ?? '0') > 0;
        if (!over) return null;
        const there = {}, rest = {};
        for (const k of ['opacity', 'transform', 'scale', 'rotate', 'filter', 'height', 'width']) if ((now[k] ?? '') !== (was[k] ?? '')) {
          there[k] = now[k] ?? unset(k);
          if (/^(height|width)$/.test(k)) rest[k] = 'auto';
        }
        // Play puts what floats in place with `translate`, so a slide goes on `transform`.
        if ((now.translate ?? '') !== (was.translate ?? '') && now.translate && !there.transform) there.transform = `translate(${split(now.translate, ' ').filter(Boolean).join(', ')})`;
        if (!Object.keys(there).length) return null;
        const frames = end ? [['from', rest], ['to', there]] : [['from', there], ['to', rest]];
        return `${make(end ? 'close' : 'open', frames.filter(([, d]) => Object.keys(d).length))} ${split(was['transition-duration'], ',')[0].trim()} ${was['transition-timing-function'] ?? 'ease'} both`;
      };
      if (!e.base.animation) { const enter = moved(starts[i], false); if (enter) e.base.animation = enter; }
      const leave = ends[i].animation && ends[i].animation !== was.animation ? ends[i].animation : moved(ends[i], true);
      if (leave) e.states.push({ selector: '&[data-state="closed"]', decls: { animation: leave } });
    });
  }

  /// The states in which `selector`, a rule of `owner`, reaches `e`: `&:hover`, `&:hover:not(:focus)`,
  /// or `.group\/card:hover &` when an element around or beside `e` carries the state.
  waits(selector, e, owner, states, mark) {
    const at = new Map();
    const holds = (on) => matches(selector, e, { self: owner, dynamic: (name, x) => { at.set(name, x); return on[name]; } });
    // Every choice of on, off or either, the loosest first. It does not hold with all of them off.
    let picks = [{}];
    if (states.length === 1) picks = [{ [states[0]]: true }];
    else for (const s of states) picks = picks.flatMap((p) => [p, { ...p, [s]: true }, { ...p, [s]: false }]);
    const size = (p) => Object.keys(p).length;
    picks.sort((a, b) => size(a) - size(b));
    const found = [];
    for (const pick of picks) {
      if (found.some((f) => Object.keys(f).every((k) => f[k] === pick[k]))) continue;
      const free = states.filter((s) => !(s in pick));
      let every = true;
      for (let n = 0; every && n < 1 << free.length; n++) every = holds({ ...pick, ...Object.fromEntries(free.map((s, i) => [s, !!(n >> i & 1)])) });
      if (every) found.push(pick);
    }
    const group = /\.((?:group|peer)(?:\\\/[\w-]+)?)/.exec(selector)?.[1];
    return found.map((pick) => {
      const own = [], near = new Map();
      for (const [name, on] of Object.entries(pick)) {
        const x = at.get(name), test = on ? `:${name}` : `:not(:${name})`;
        const beside = x !== e && x?.parent === e.parent;
        let around = false;
        for (let p = e.parent; p; p = p.parent) around ||= p === x;
        const known = x === owner && mark ? escape(mark) : group;
        if (known && (around || beside)) { const key = `.${known}|${beside ? '~ ' : ''}`; near.set(key, (near.get(key) ?? '') + test); } else own.push(test);
      }
      return [...near].map(([key, tests]) => { const [name, link] = key.split('|'); return `${name}${tests} ${link}`; }).join('') + '&' + own.join('');
    });
  }

  /// What Tailwind's reset gives this element, where Sheet's own defaults differ.
  reset(e, base) {
    const out = {};
    const tag = e.tag;
    const has = (re) => Object.keys(base).some((k) => re.test(k));
    if (!e.svg) {
      if (/^(h[1-6]|p|blockquote|figure|dl|dd|pre|ul|ol|menu|hr)$/.test(tag)) for (const s of ['top', 'bottom']) out[`margin-${s}`] = '0px';
      if (/^(ul|ol|menu)$/.test(tag)) { out['padding-left'] = '0px'; out['list-style'] = 'none'; }
      if (/^h[1-6]$/.test(tag)) { out['font-size'] = 'inherit'; out['font-weight'] = 'inherit'; }
      if (tag === 'a') out['text-decoration-line'] = 'none';
      if (/^(button|input|select|textarea)$/.test(tag)) {
        Object.assign(out, { 'font-size': 'inherit', 'line-height': 'inherit' });
        if (!has(/^background/)) out['background-color'] = 'transparent';
        if (!has(/^border-.*width/)) for (const s of SIDES) out[`border-${s}-width`] = '0px';
        if (!has(/^padding/)) for (const s of SIDES) out[`padding-${s}`] = '0px';
      }
      if (/^(code|kbd|samp|pre)$/.test(tag) && !base['font-family']) out['font-family'] = tag === 'kbd' ? 'inherit' : 'ui-monospace, SFMono-Regular, Menlo, monospace';
      if (tag === 'img') { out.display = 'block'; out['max-width'] = '100%'; }
      if (has(/^((min|max)-)?(width|height)$|^flex|^padding|^border-.*width/)) out['box-sizing'] = 'border-box';
      for (const s of SIDES) if (base[`border-${s}-width`] && base[`border-${s}-width`] !== '0px') {
        out[`border-${s}-style`] = 'solid';
        out[`border-${s}-color`] = this.names.has('border') ? 'var(--border)' : 'currentcolor';
      }
    } else if (tag === 'svg') { out.display = 'block'; }
    // Sheet has no table layout, so a table is a column of rows that share their width.
    if (/^(table|thead|tbody|tfoot)$/.test(tag)) Object.assign(out, { display: 'flex', 'flex-direction': 'column', 'align-items': 'stretch' });
    if (tag === 'tr') out.display = 'flex';
    if (tag === 'caption') out.order = '-1';
    if (/^(td|th)$/.test(tag)) {
      out.flex = `${e.attrs.colspan ?? 1} 1 0px`; out['min-width'] = '0px';
      if (base['vertical-align'] === 'middle') { out.display = 'flex'; out['align-items'] = 'center'; out['justify-content'] = { right: 'flex-end', center: 'center' }[base['text-align']] ?? 'flex-start'; }
    }
    if (tag === 'table' && /bottom/.test(base['caption-side'] ?? '')) for (const c of e.children) if (c.tag === 'caption') c.last = true;
    if (e.last) out.order = '1';
    for (const [k, v] of Object.entries(base)) { delete out[k]; out[k] = v; }
    if (/^(table|thead|tbody|tfoot|tr|td|th)$/.test(tag) && /^table/.test(out.display)) out.display = 'flex';
    // A share of a parent as wide as its content is its own content's width.
    if (/^1( 1 0(%|px)?)?$/.test(out.flex ?? '') && e.parent && (/^(fit|max)-content$/.test(e.parent.base.width ?? e.parent.base['max-width'] ?? '') || /inline/.test(e.parent.base.display ?? ''))) out.flex = '1 1 auto';
    if (e.panel) e.whole = { ...out };
    if (e.floating) for (const k of ['position', ...SIDES, 'translate', 'transform', 'z-index']) delete out[k];
    if (e.floating && 'hidden' in e.attrs) Object.assign(out, { position: 'absolute', 'z-index': '50' });
    else if (e.floating === 'below') Object.assign(out, { position: 'absolute', top: '100%', left: '0px', 'margin-top': '8px', 'z-index': '10' });
    if (e.present) out.display = /^(checked|indeterminate|on)$/.test(e.attrs['data-state']) ? base.display ?? 'inline' : 'none';
    for (const s of SIDES) if (out[`border-${s}-width`] === '0px') { delete out[`border-${s}-style`]; delete out[`border-${s}-color`]; }
    if (out['outline-style'] === 'none' || (!out['outline-width'] && !out['outline-style'])) for (const k of Object.keys(out)) if (k.startsWith('outline')) delete out[k];
    if (out.animation === 'none') for (const k of Object.keys(out)) if (k.startsWith('animation')) delete out[k];
    if (out['pointer-events']) delete out['pointer-events'];
    if (out.position === 'fixed') out.position = 'absolute';
    return out;
  }
}

const DARK = '[data-theme="dark"] &';
const OTHER = { open: 'closed', closed: 'open', checked: 'unchecked', unchecked: 'checked', on: 'off', off: 'on', active: 'inactive', inactive: 'active' };
/// The attributes that say the same as each `data-state`.
const SAYS = { open: ['open', 'panel-open', 'popup-open'], closed: ['closed'], checked: ['checked', 'selected'], unchecked: ['unchecked'], on: ['pressed'], off: [], active: ['active', 'selected'], inactive: [] };
const TURNS = [
  {
    turn(attrs) {
      const was = attrs['data-state'], now = OTHER[was];
      if (!now) return null;
      const next = { ...attrs, 'data-state': now }, item = 'cmdk-item' in attrs;
      for (const n of item ? [] : SAYS[was]) delete next[`data-${n}`];
      for (const n of item ? [] : SAYS[now]) next[`data-${n}`] = '';
      for (const n of item ? [] : ['aria-checked', 'aria-pressed', 'aria-selected', 'aria-expanded']) if (n in next) next[n] = String(/^(open|checked|on|active)$/.test(now));
      return next;
    },
    test: (attrs) => `[data-state="${attrs['data-state']}"]`,
  },
  // A field shows its placeholder until something is picked.
  { turn: ({ 'data-placeholder': held, ...next }) => (held === undefined ? null : next), test: () => ':not([data-placeholder])' },
];
/// What a property is when nothing sets it.
const unset = (k) => (/^(color|font-|line-height|letter-spacing|text-align|white-space)/.test(k) ? 'inherit' : /^border-.*-color$/.test(k) ? 'currentcolor' : k === 'background-color' ? 'transparent' : /^(padding|margin)-|-width$|-radius$/.test(k) && !/^(min|max)-/.test(k) ? '0px' : k === 'opacity' ? '1' : /^(max-|box-shadow|transform|translate|rotate|scale|filter|backdrop-filter|text-decoration-line|background-image|border-.*-style)/.test(k) ? 'none' : /^(width|height|top|right|bottom|left|z-index|min-|align-self|flex-basis)/.test(k) ? 'auto' : /^overflow/.test(k) ? 'visible' : k === 'position' ? 'static' : 'initial');

const hash = (s) => { let n = 5381; for (let i = 0; i < s.length; i++) n = (n * 33 ^ s.charCodeAt(i)) >>> 0; return n.toString(36); };
const push = (map, key, rule) => { if (map.has(key)) map.get(key).push(rule); else map.set(key, [rule]); };
export const escape = (c) => c.replace(/^(\d)/, '\\3$1 ').replace(/[^\w\-\\]|(?<=\\3\d) /g, (x) => (x === ' ' ? ' ' : `\\${x}`));
