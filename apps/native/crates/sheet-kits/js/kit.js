// Reads a shadcn-compatible kit's own source and says what each component looks like, as
// plain layers and CSS. Runs in a bare interpreter: no files, network, timers or DOM.

import './host.js';
import { transform } from 'sucrase';
import * as React from './react.js';
import { packageFor, run } from './packages.js';
import { index } from './select.js';
import { designSystem, collapse, keepClass } from './style.js';

const { createElement: h } = React;
const pascal = (s) => s.replace(/(^|[^A-Za-z0-9]+)(\w)/g, (_, __, c) => c.toUpperCase()).replace(/[^A-Za-z0-9]/g, '');
const kebab = (s) => s.replace(/([a-z0-9])([A-Z])/g, '$1-$2').replace(/([A-Z])([A-Z][a-z])/g, '$1-$2').toLowerCase();
const words = (s) => kebab(s).split(/[-_\s]+/).filter(Boolean).map((w) => w[0].toUpperCase() + w.slice(1)).join(' ');
const base = (p) => p.split('/').pop().replace(/\.\w+$/, '');
const OVERLAYS = /^(alert-dialog|dialog|drawer|sheet|popover|tooltip|hover-card|preview-card|dropdown-menu|context-menu|menu|menubar|select|combobox|autocomplete|date-picker|command-dialog)/;
const CLOSED_FIRST = /^(select|combobox|autocomplete|menubar|date-picker)/;

const GROUPS = [
  ['Actions', /^(button|toggle|dropdown|copy-button|fab|link|.*-button$|theme-|toolbar)/],
  ['Forms', /^(input|textarea|select|native-select|checkbox|radio|switch|slider|form|field|label|combobox|autocomplete|calendar|date|otp|number-field|color-picker|file|dropzone|tags|rating|.*-(input|field|picker)$)/],
  ['Navigation', /^(tabs|breadcrumb|pagination|navigation|menubar|menu|sidebar|command|stepper|dock|.*-nav$)/],
  ['Overlays', /^(dialog|alert-dialog|drawer|sheet|popover|tooltip|hover-card|preview-card|context-menu|modal)/],
  ['Feedback', /^(alert|sonner|toast|progress|spinner|skeleton|empty|status|loading|meter|badge|banner|announcement|loader|animated-circular)/],
  ['Data', /^(table|chart|avatar|card|item|list|kanban|gantt|tree|data-|stat|timeline|code|kbd|carousel|marquee|.*-(card|chart|table|list|text)$|text-|number-)/],
  ['Layout', /^(accordion|collapsible|separator|resizable|scroll-area|aspect-ratio|frame|group|bento|grid|.*-(grid|pattern|frame)$)/],
];
const groupOf = (name) => GROUPS.find(([, re]) => re.test(name))?.[0] ?? 'More';

const state = { items: new Map(), base: new Map(), modules: new Map(), exports: null, styles: null, atoms: new Map(), atomOf: new Map() };

// ---- Modules -------------------------------------------------------------------------------

const files = (item) => (item.files ?? []).filter((f) => typeof f.content === 'string');
const isCode = (f) => /\.(tsx|jsx|ts|js)$/.test(f.path) || /registry:(ui|component|hook|lib|block|example)/.test(f.type ?? '') && !/\.\w+$/.test(f.path);

function resolve(from, id) {
  const wanted = [];
  if (id.startsWith('.')) {
    const at = from.path.split('/').slice(0, -1);
    for (const p of id.split('/')) { if (p === '..') at.pop(); else if (p !== '.') at.push(p); }
    wanted.push(...at);
  } else wanted.push(...id.replace(/^[@~#]\/?/, '').split('/'));
  const name = wanted[wanted.length - 1].replace(/\.(tsx?|jsx?)$/, '');
  wanted[wanted.length - 1] = name;
  let best = null, top = 0;
  for (const f of state.byName.get(name) ?? []) {
    if (f === from) continue;
    // An example drawn for another kit takes that kit's parts wherever it has them.
    let score = from.sample && !from.own ? (f.own ? 100 : 1) : f.own ? 1.5 : 1;
    for (const path of [f.path, f.target].filter(Boolean)) {
      const have = path.replace(/\.\w+$/, '').split('/');
      if (have[have.length - 1] === 'index') have.pop();
      let n = 0;
      while (n < have.length && n < wanted.length && have[have.length - 1 - n] === wanted[wanted.length - 1 - n]) n++;
      if (!(from.sample && !from.own)) score = Math.max(score, n + (f.own ? 0.5 : 0));
    }
    if (score > top) { top = score; best = f; }
  }
  return best;
}

function load(file) {
  if (state.modules.has(file)) return state.modules.get(file).exports;
  const module = { exports: {} };
  state.modules.set(file, module);
  let code;
  try { code = transform(file.content, { transforms: ['typescript', 'jsx', 'imports'], production: true, jsxPragma: '__h', jsxFragmentPragma: '__F' }).code; } catch (e) { state.modules.delete(file); throw new Error(`${file.path} could not be read: ${e.message}`); }
  const kept = run.variants; run.variants = [];
  const need = (id) => {
    if (/^(https?:|.*\.css$|.*\.(svg|png|jpe?g|json)$)/.test(id)) return { default: {} };
    if (/(^|\/)lib\/(utils|cn)$/.test(id) || id === '@/lib/utils' || id === 'cn') return utils(file, id);
    if (id.startsWith('.') || /^[@~#]\//.test(id) || /^@\w+\/ui\//.test(id) || id.includes('/registry/')) {
      const f = resolve(file, id);
      if (f) return load(f);
      return packageFor(id);
    }
    return packageFor(id);
  };
  try {
    new Function('require', 'module', 'exports', '__h', '__F', 'React', code)(need, module, module.exports, h, React.Fragment, React);
  } catch (e) { state.modules.delete(file); run.variants = kept; throw e; }
  file.variants = run.variants; run.variants = kept;
  const lone = module.exports.default;
  if (typeof lone === 'function' && !file.sample && !components(module.exports).length) module.exports[/^[A-Z]\w+$/.test(lone.name) ? lone.name : pascal(base(file.path))] = lone;
  for (const [k, v] of Object.entries(module.exports)) {
    const f = v?.$$forward ?? v;
    if (/^[A-Z]/.test(k) && (typeof f === 'function' || v?.$$forward) && !state.atomOf.has(v)) state.atomOf.set(v, { file, name: k });
  }
  return module.exports;
}

const utils = (file, id) => {
  const own = resolve(file, id);
  const shared = packageFor('cn');
  if (!own) return shared;
  try { return { ...load(own), cn: shared.cn }; } catch { return shared; }
};

const components = (exports) => Object.entries(exports).filter(([k, v]) => /^[A-Z][a-zA-Z0-9]*$/.test(k) && /[a-z]/.test(k) && (typeof v === 'function' || v?.$$forward) && !v.$$icon);

// ---- Rendering -------------------------------------------------------------------------------

/// The tree `el` draws, with classes split out and parents linked.
function draw(el, { mark = false } = {}) {
  React.resetIds(); run.menu = false; run.ids = 0;
  let uses = 0;
  const locals = {};
  const hooks = {
    style: (css) => { for (const m of css.matchAll(/(--[\w-]+)\s*:\s*([^;}]+)/g)) locals[m[1]] ??= m[2].trim(); },
    component: !mark ? undefined : (node, inner) => {
      const type = node.type;
      if (node.$seen || !state.atomOf.has(type)) return undefined;
      const atom = atomFor(type);
      if (!atom) return undefined;
      const props = atom.read(node.props);
      if (!props) return undefined;
      const id = ++uses;
      const kids = node.props.children;
      atom.used = true; if (kids != null) atom.filled = true;
      const drawn = inner({ ...node, $seen: true, props: { ...node.props, ...(atom.slot && kids != null ? { children: h(Mark, { id }, kids) } : {}) } });
      if (drawn.length === 1 && typeof drawn[0] !== 'string') drawn[0].use = { id, atom, props, kids: kids != null };
      return drawn;
    },
  };
  const Mark = Object.assign(() => null, {});
  const inner = hooks.component;
  hooks.component = (node, render) => {
    if (node.type === Mark) {
      return render(node.props.children).map((c) => { if (typeof c === 'string') return { text: c, slot: node.props.id }; c.slot = node.props.id; return c; });
    }
    return inner?.(node, render);
  };
  const roots = React.render(el, hooks);
  const link = (e, parent) => {
    e.classes = (e.attrs.class ?? '').split(/\s+/).filter(Boolean);
    // Menus light up the item under the pointer through focus or an attribute of their own.
    if (/^(option|menuitem)/.test(e.attrs.role ?? '')) for (const c of [...e.classes]) {
      const lit = c.replace(/^(focus|data-highlighted|data-\[highlighted\]|data-\[selected='?true'?\]|aria-selected):/, 'hover:');
      if (lit !== c && !e.classes.includes(lit)) e.classes.push(lit);
    }
    e.parent = parent;
    // Text that came through a slot keeps the mark on its parent.
    e.children = e.children.map((c) => (typeof c !== 'string' && c.text !== undefined ? ((e.texts ??= new Set()).add(c.slot), c.text) : c));
    e.children.forEach((c) => typeof c !== 'string' && link(c, e));
  };
  const out = roots.map((r) => (typeof r !== 'string' && r.text !== undefined ? r.text : r));
  // Roots drawn side by side are siblings, so `first:` and `last:` tell them apart.
  const top = { tag: '#root', classes: [], attrs: {}, children: out, parent: null, base: {}, env: {} };
  out.forEach((r) => typeof r !== 'string' && link(r, top));
  index(top);
  state.styles.use({ names: state.names, locals, width: state.width });
  return out;
}

/// Draws something else in the middle of a drawing, and leaves that one as it was.
const aside = (f) => {
  const { open, menu, ids } = run;
  run.open = false;
  try { return React.apart(f); } finally { run.open = open; run.menu = menu; run.ids = ids; }
};

const elements = (e) => e.children.filter((c) => typeof c !== 'string');
const slotOf = (e) => e.attrs['data-slot'];

// ---- Variants --------------------------------------------------------------------------------

const PROBE = '\u2063probe\u2063';
const SKIP_AXES = /^(className|as|asChild|type|side|align|position|mode|direction|collapsible|captionLayout|buttonVariant|children|id|href|name|role|color[A-Z].*|dir|theme|method|target)$/;

/// The props of a component that change its look, from its cva calls, its types and its nature.
function axesOf(file, name) {
  const axes = [];
  const add = (prop, options, value) => { if (!SKIP_AXES.test(prop) && /^[a-z][A-Za-z0-9]*$/.test(prop) && options.length > 1 && options.length <= 24 && !axes.some((a) => a.name === prop)) axes.push({ name: prop, options, value: options.includes(value) ? value : options[0] }); };
  const source = file.content;
  const start = source.search(new RegExp(`(function|const)\\s+${name}\\b`));
  const body = start < 0 ? '' : source.slice(start, start + 200 + Math.max(source.slice(start + 1).search(/\n(function|const|export)\b/), 1200));
  for (const config of file.variants ?? []) for (const [k, v] of Object.entries(config.variants ?? {})) {
    if (!new RegExp(`\\b${k}\\b`).test(body) && !new RegExp(`\\{\\s*\\.\\.\\.`).test(body)) continue;
    const options = Object.keys(v);
    if (options.every((o) => o === 'true' || o === 'false')) { if (!axes.some((a) => a.name === k)) axes.push({ name: k, options: [false, true], value: String(config.defaultVariants?.[k] ?? false) === 'true' }); } else add(k, options, config.defaultVariants?.[k]);
  }
  for (const m of body.matchAll(/\b([a-z]\w*)\??\s*:\s*((?:\|?\s*"[\w-]+"\s*){2,})/g)) add(m[1], [...m[2].matchAll(/"([\w-]+)"/g)].map((x) => x[1]), new RegExp(`\\b${m[1]}\\s*=\\s*"([\\w-]+)"`).exec(body)?.[1]);
  if (/\borientation\s*=\s*"horizontal"/.test(body)) add('orientation', ['horizontal', 'vertical'], 'horizontal');
  return axes;
}

const combosOf = (axes) => {
  let kept = [], n = 1;
  for (const a of axes) if (n * a.options.length <= 128) { kept.push(a); n *= a.options.length; }
  return [kept, kept.reduce((all, a) => all.flatMap((c) => a.options.map((o) => ({ ...c, [a.name]: o }))), [{}])];
};

function atomFor(type) {
  if (state.atoms.has(type)) return state.atoms.get(type);
  state.atoms.set(type, null);
  const { file, name } = state.atomOf.get(type);
  const atom = file.item && !file.sample ? makeAtom(type, file, name) : null;
  state.atoms.set(type, atom);
  return atom;
}

/// A component worth linking: one element with its own looks, or the only thing its file has.
function makeAtom(type, file, name) {
  const mine = components(state.modules.get(file).exports);
  const primary = mine.find(([k]) => k === pascal(base(file.path)))?.[1] ?? mine[0]?.[1];
  if (primary !== type) return null;
  const axes = axesOf(file, name);
  let empty = false;
  const probe = (props) => { try { return aside(() => draw(empty ? h(type, props) : h(type, props, PROBE))); } catch { return null; } };
  try { empty = /^(input|textarea)$/.test(aside(() => draw(h(type, {})))[0]?.tag ?? ''); } catch { /* it needs content */ }
  const plain = probe({});
  if (!plain || plain.length !== 1 || typeof plain[0] === 'string' || plain[0].floating) return null;
  const root = plain[0];
  let slots = 0;
  const walk = (e, f) => { f(e); elements(e).forEach((c) => walk(c, f)); };
  walk(root, (e) => { for (const c of e.children) if (typeof c === 'string' && c.includes(PROBE)) slots += c === PROBE ? 1 : 9; for (const v of Object.values(e.attrs)) if (v.includes(PROBE)) slots += 9; });
  if (slots > 1) return null;
  const flat = (t) => JSON.stringify(t, (k, v) => (k === 'parent' || k === '$at' || k === '$elements' ? undefined : v));
  const role = root.attrs.role;
  if (/^(checkbox|switch|radio)$/.test(role ?? '') && !slots) axes.push({ name: 'checked', options: [false, true], value: role === 'switch' || role === 'checkbox' });
  else if ('aria-pressed' in root.attrs && !axes.some((a) => a.name === 'pressed')) axes.push({ name: 'pressed', options: [false, true], value: false });
  if ((/^(button|input|textarea)$/.test(root.tag) || role === 'combobox') && !axes.some((a) => a.name === 'disabled')) axes.push({ name: 'disabled', options: [false, true], value: false });
  // Keep the axes that change something.
  let other = false;
  const real = axes.filter((a) => {
    const usual = flat(probe({ [a.name]: a.value }) ?? []);
    let differs = false;
    for (const o of a.options) if (o !== a.value) {
      const t = probe({ [a.name]: o });
      if (t && (t.length !== 1 || t[0].tag !== root.tag)) other = true;
      if (t && !differs) differs = flat(t) !== usual;
    }
    return differs;
  });
  // A component is one element: options that turn it into another stay plain layers.
  if (other) return null;
  if (!real.some((a) => a.name !== 'disabled') && mine.length > 1) return null;
  const texts = {};
  if (!slots && /^(input|textarea)$/.test(root.tag)) Object.assign(texts, { placeholder: 'Placeholder', value: '' });
  const [kept, combos] = combosOf(real);
  if (kept.length > 1 && combos.some((c) => { const t = probe(c); return t && (t.length !== 1 || t[0].tag !== root.tag); })) return null;
  if (!slots && root.children.length === 0 && Object.keys(root.attrs).length === 0 && !root.classes.length) return null;
  const atom = {
    type, file, symbol: name, item: file.item.name, axes: kept, slot: slots === 1, texts,
    read(props) {
      if (props.asChild || props.render) return null;
      const out = {};
      for (const a of kept) {
        const raw = props[a.name] ?? (a.name === 'checked' ? props.defaultChecked : a.name === 'pressed' ? props.defaultPressed : undefined);
        const v = raw === undefined || raw === null ? (typeof a.value === 'boolean' ? false : a.value) : raw;
        if (!a.options.includes(v)) return null;
        out[a.name] = v;
      }
      for (const a of real) if (!kept.includes(a) && props[a.name] !== undefined && props[a.name] !== a.value) return null;
      for (const t of Object.keys(texts)) out[t] = String(props[t] ?? (t === 'value' ? props.defaultValue : undefined) ?? '');
      return out;
    },
    drawn: new Map(),
    look(combo) {
      const key = JSON.stringify(kept.map((a) => combo[a.name]));
      if (!this.drawn.has(key)) {
        const [r] = aside(() => draw(h(type, { ...combo, ...(Object.keys(texts).length ? { placeholder: PROBE, value: PROBE } : {}) }, ...(slots ? [PROBE] : []))));
        walk(r, (e) => { if (e.children.includes(PROBE)) { e.holds = true; e.children = e.children.filter((c) => c !== PROBE); } });
        r.holdsLive = slots === 1; walk(r, (e) => { e.holdsLive = slots === 1; });
        state.styles.both([r]);
        this.drawn.set(key, r);
      }
      return this.drawn.get(key);
    },
    combos, fallback: null,
  };
  return atom;
}

// ---- A component as TSX and CSS ----------------------------------------------------------------

const str = (v) => JSON.stringify(v);
const test = (a, v) => (typeof v === 'boolean' ? (v ? a.name : `!${a.name}`) : `${a.name} === ${str(v)}`);

/// The condition that holds for exactly `set` of the combinations, and a name for it.
function when(atom, set) {
  const { axes, combos } = atom;
  if (set.length === combos.length) return null;
  const picks = axes.map((a) => a.options.filter((o) => set.some((c) => c[a.name] === o)));
  const size = picks.reduce((n, p) => n * p.length, 1);
  const any = (a, p) => { const s = p.map((o) => test(a, o)).join(' || '); return p.length > 1 ? `(${s})` : s; };
  if (size === set.length) {
    const used = axes.map((a, i) => [a, picks[i]]).filter(([a, p]) => p.length < a.options.length);
    return { test: used.map(([a, p]) => any(a, p)).join(' && '), name: used.map(([a, p]) => p.map((o) => (typeof o === 'boolean' ? (o ? a.name : `not-${a.name}`) : axes.some((b) => b !== a && b.options.includes(o)) ? kebab(`${a.name}-${o}`) : kebab(o))).join('-')).join('-') };
  }
  // Any other set is covered by blocks of options, each grown from a combination not yet covered.
  const inside = (p, c) => axes.every((a, i) => p[i].includes(c[a.name]));
  const left = new Set(set), blocks = [];
  for (const c of set) if (left.has(c)) {
    let block = axes.map((a) => [c[a.name]]);
    axes.forEach((a, i) => { for (const o of a.options) if (!block[i].includes(o)) { const wider = block.map((p, n) => (n === i ? [...p, o] : p)); if (combos.every((x) => !inside(wider, x) || set.includes(x))) block = wider; } });
    for (const x of left) if (inside(block, x)) left.delete(x);
    blocks.push(block);
  }
  return { test: blocks.map((b) => `(${axes.map((a, i) => [a, b[i]]).filter(([a, p]) => p.length < a.options.length).map(([a, p]) => any(a, p)).join(' && ')})`).join(' || '), name: null };
}

function writeAtom(atom, slug) {
  const css = [], late = [], used = new Set(), motion = new Map();
  const trees = atom.combos.map((c) => [c, atom.look(c)]);
  const unique = (n) => { let k = n; for (let i = 2; used.has(k); i++) k = `${n}-${i}`; used.add(k); return k; };
  const rules = (list, name, map) => {
    const groups = new Map();
    const props = new Set(list.flatMap(([, e]) => Object.keys(map(e))));
    for (const p of props) {
      const values = new Map();
      for (const [c, e] of list) { const v = map(e)[p]; if (v !== undefined) (values.get(v) ?? values.set(v, []).get(v)).push(c); }
      // A look shared by some options of one prop goes on each option, so a class reads as one.
      const parts = [...values].flatMap(([v, set]) => {
        const axis = set.length === list.length ? null : atom.axes.find((a) => { const own = a.options.filter((o) => set.some((c) => c[a.name] === o)); return own.length < a.options.length && set.length === list.filter(([c]) => own.includes(c[a.name])).length; });
        return axis ? axis.options.filter((o) => set.some((c) => c[axis.name] === o)).map((o) => [v, set.filter((c) => c[axis.name] === o)]) : [[v, set]];
      });
      for (const [v, set] of parts) { const k = set.map((c) => atom.combos.indexOf(c)).join(); (groups.get(k) ?? groups.set(k, { set, decls: {} }).get(k)).decls[p] = v; }
    }
    return [...groups.values()].sort((a, b) => b.set.length - a.set.length);
  };
  const suffixes = new Map();
  const classFor = (name, set, here) => {
    if (set.length === here.length) return { cls: name, cond: null };
    const w = when(atom, set) ?? { test: null, name: '' };
    if (!w.test) return { cls: name, cond: null };
    const key = `${name}|${w.test}`;
    if (!suffixes.has(key)) suffixes.set(key, unique(`${name}-${w.name && w.name.length < 40 ? w.name : `mix-${suffixes.size + 1}`}`));
    return { cls: suffixes.get(key), cond: w.test };
  };
  const text = (d) => Object.entries(collapse(d)).map(([k, v]) => `  ${k}: ${v};`).join('\n');

  const element = (list, name, depth) => {
    const here = list.map(([c]) => c), e0 = list[0][1], pad = '  '.repeat(depth);
    const wears = new Map();
    const wear = (set) => { const c = classFor(name, set, here); wears.set(c.cls, c.cond); return c.cls; };
    for (const g of rules(list, name, (e) => e.base)) css.push(`.${wear(g.set)} {\n${text(g.decls)}\n}`);
    const states = new Set(list.flatMap(([, e]) => e.states.map((s) => s.selector)).filter((s) => !s.startsWith('@')));
    for (const [, e] of list) for (const s of e.states) if (s.selector.startsWith('@')) { const [, name, at] = /^@keyframes (\S+) (.+)$/.exec(s.selector); (motion.get(name) ?? motion.set(name, new Map()).get(name)).set(at, s.decls); }
    for (const s of [...states].sort((a, b) => flips(a) - flips(b) || a.includes(':') - b.includes(':'))) for (const g of rules(list, name, (e) => e.states.find((x) => x.selector === s)?.decls ?? {})) late.push(`${s.replaceAll('&', `.${wear(g.set)}`)} {\n${text(g.decls)}\n}`);
    const reach = new Set(list.flatMap(([, e]) => (e.reach ?? []).map((s) => s.selector)));
    for (const s of reach) for (const g of rules(list, name, (e) => Object.assign({}, ...e.reach.filter((x) => x.selector === s).map((x) => x.decls)))) late.push(`${s.replaceAll('&', `.${wear(g.set)}`)} {\n${text(g.decls)}\n}`);
    const always = [...wears].filter(([, c]) => !c).map(([n]) => n), some = [...wears].filter(([, c]) => c);
    for (const c of new Set(list.flatMap(([, e]) => e.classes))) if (keepClass(c)) always.push(c);
    let attrs = '';
    if (some.length) attrs += ` className={\`${always.join(' ')}${some.map(([n, c]) => `\${${c} ? " ${n}" : ""}`).join('')}\`}`;
    else if (always.length) attrs += ` className=${str(always.join(' '))}`;
    const keys = new Set(list.flatMap(([, e]) => Object.keys(cleanAttrs(e))));
    for (const k of keys) {
      const jsx = k === 'for' ? 'htmlFor' : k;
      if (k in atom.texts) { attrs += ` ${k}={${k}}`; continue; }
      const values = new Map();
      for (const [c, e] of list) { const v = cleanAttrs(e)[k]; (values.get(v) ?? values.set(v, []).get(v)).push(c); }
      if (values.size === 1) { attrs += ` ${jsx}=${attr([...values.keys()][0])}`; continue; }
      const entries = [...values].sort((a, b) => b[1].length - a[1].length);
      const rest = entries.shift()[0];
      attrs += ` ${jsx}={${entries.reduceRight((no, [v, set]) => `${wrap(when(atom, set).test)} ? ${v === undefined ? 'null' : str(v)} : ${no}`, rest === undefined ? 'null' : str(rest))}}`;
    }
    const lines = [];
    if (atom.slot && list.some(([, e]) => e.holds)) lines.push(`${pad}  {children}`);
    const seen = [], kids = new Map();
    for (const [c, e] of list) { const n = {}; for (const k of e.children) { const id = typeof k === 'string' ? '#text' : `${k.tag}/${slotOf(k) ?? ''}`; n[id] = (n[id] ?? 0) + 1; const key = `${id}/${n[id]}`; if (!kids.has(key)) { kids.set(key, []); seen.push(key); } kids.get(key).push([c, k]); } }
    for (const key of seen) {
      const got = kids.get(key);
      const set = got.map(([c]) => c);
      let body;
      if (key.startsWith('#text')) {
        const values = new Set(got.map(([, t]) => t));
        body = values.size === 1 ? `{${str(got[0][1])}}` : `{${got.reduceRight((no, [c, t]) => (no === null ? str(t) : `${wrap(when(atom, [c])?.test ?? 'true')} ? ${str(t)} : ${no}`), null)}}`;
        if (set.length < here.length) body = `{${wrap(when(atom, set).test)} && ${body.slice(1, -1)}}`;
      } else {
        const k = got[0][1], part = slotOf(k) ? slotOf(k).replace(`${kebab(atom.symbol)}-`, '') : k.tag;
        const child = element(got, unique(`${name}-${kebab(part).replace(/[^a-z0-9-]/g, '')}`), depth + (set.length < here.length ? 2 : 1));
        body = set.length < here.length ? `{${wrap(when(atom, set).test)} && (\n${child}\n${pad}  )}` : child.trimStart();
      }
      lines.push(`${pad}  ${body}`);
    }
    return lines.length ? `${pad}<${e0.tag}${attrs}>\n${lines.join('\n')}\n${pad}</${e0.tag}>` : `${pad}<${e0.tag}${attrs} />`;
  };
  const body = element(trees, unique(`${slug}-${kebab(atom.symbol)}`), 2);
  const args = [...atom.axes.map((a) => `${a.name} = ${str(a.value)}`), ...Object.entries(atom.texts).map(([k, v]) => `${k} = ${str(v)}`)];
  const types = [...atom.axes.map((a) => `  ${a.name}?: ${typeof a.value === 'boolean' ? 'boolean' : a.options.map(str).join(' | ')}`), ...Object.keys(atom.texts).map((k) => `  ${k}?: string`)];
  if (atom.slot) { args.push(`children = ${fragment((atom.worded ? null : atom.fallback) ?? [words(atom.symbol)])}`); types.push('  children?: React.ReactNode'); }
  const code = types.length ? `type ${atom.symbol}Props = {\n${types.join('\n')}\n}\n\nexport function ${atom.symbol}({ ${args.join(', ')} }: ${atom.symbol}Props) {\n  return (\n${body}\n  )\n}\n` : `export function ${atom.symbol}() {\n  return (\n${body}\n  )\n}\n`;
  const frames = [...motion].map(([name, steps]) => `@keyframes ${name} {\n${[...steps].map(([at, d]) => `${at} {\n${text(d)}\n}`).join('\n')}\n}`);
  return { code, css: [...css, ...late, ...frames].join('\n') };
}

/// Whether a state is one that a press leaves behind. Those come last, over hover.
const flips = (selector) => /\[data-(state|placeholder)/.test(selector);
const wrap = (s) => (/\|\||&&/.test(s) ? `(${s})` : s);
const attr = (v) => (/["\\&<>{}\n]/.test(v) ? `{${str(v)}}` : `"${v}"`);
const camel = (k) => (k.startsWith('--') ? str(k) : k.startsWith('-') ? str(k) : k.replace(/-(\w)/g, (_, c) => c.toUpperCase()));

/// Static layers as JSX, for what a slot holds until someone fills it.
function fragment(nodes) {
  const one = (n) => {
    if (typeof n === 'string') return `{${str(n)}}`;
    if (n.t === 'text') return `{${str(n.text)}}`;
    const attrs = Object.entries(n.attrs).map(([k, v]) => ` ${k === 'for' ? 'htmlFor' : k}=${attr(v)}`).join('');
    const style = Object.entries(n.styles).map(([k, v]) => `${camel(k)}: ${str(v)}`).join(', ');
    return `<${n.tag}${attrs}${style ? ` style={{ ${style} }}` : ''}${n.children.length ? `>${n.children.map(one).join('')}</${n.tag}>` : ' />'}`;
  };
  return `<>${nodes.map(one).join('')}</>`;
}

/// What Play reads to work a control: its state, what it opens, and where that goes.
const WIRES = /^(id|aria-controls|data-state|data-placeholder|data-type|data-side|data-align|cmdk-(input|list|group|item))$/;
const STATES = /^(open|closed|checked|unchecked|on|off|active|inactive)$/;
const cleanAttrs = (e) => {
  const out = {};
  for (const [k, v] of Object.entries(e.attrs)) {
    if (WIRES.test(k) && (k !== 'id' || e.panel) && (k !== 'aria-controls' || v.startsWith('ui-')) && (k !== 'data-state' || STATES.test(v))) { out[k] = v; continue; }
    if (/^(class|id|for|xmlns|name|value|type|for|data-.*|cmdk-.*|aria-(controls|labelledby|describedby|haspopup|owns|activedescendant))$/.test(k) && !(k === 'value' && /^(input|textarea|progress)$/.test(e.tag)) && !(k === 'type' && e.tag === 'input')) continue;
    if (k === 'src' && !/^(https:|data:image)/.test(v)) continue;
    if (k === 'href' && !e.svg) { out[k] = '#'; continue; }
    if (k === 'stroke' && v === 'currentColor') { out[k] = 'currentcolor'; continue; }
    if (k === 'transform' && !e.svg) continue;
    out[k] = v;
  }
  return out;
};

// ---- A composition as layers ----------------------------------------------------------------

/// The HTML attributes that change what a layer looks like, and the SVG ones that do not.
const SEEN = /^(src|value|placeholder|checked|disabled|rows|cols|colspan|rowspan|open|start)$/, UNSEEN = /^(aria-.*|role|title|lang|focusable|href)$/;
/// Focus and hover also lift a layer over its neighbours, which nobody can see in a layer.
const STACKING = /^(position|z-index)$/;
const DARK = '[data-theme="dark"] ';
/// Whether an element shows what the component does: its attributes, its words and its states.
function alike(e, look, texts) {
  const a = cleanAttrs(e), b = cleanAttrs(look), id = (v) => v?.replace(/url\([^)]*\)/g, 'url()');
  if ([...new Set([...Object.keys(a), ...Object.keys(b)])].some((k) => !(k in texts) && (e.svg ? !UNSEEN.test(k) : SEEN.test(k)) && id(a[k]) !== id(b[k]))) return false;
  const words = (x) => x.children.filter((c) => typeof c === 'string').join('\n');
  if (!look.holds && words(e) !== words(look)) return false;
  // A state that says nothing of a property leaves it as the light theme, then the layer, has it.
  const value = (x, s, k) => x.states.find((y) => y.selector === s)?.decls[k] ?? (s.startsWith(DARK) && s !== `${DARK}&` ? value(x, s.slice(DARK.length), k) : e.base[k]);
  return [...e.states, ...look.states].every((s) => Object.keys(s.decls).every((k) => STACKING.test(k) || value(e, s.selector, k) === value(look, s.selector, k)));
}

/// What a use of a component changes on its root, or null when it changes more than that.
function changes(e, look, texts = {}, top = true) {
  if (e.tag !== look.tag || !alike(e, look, texts)) return null;
  const own = {};
  for (const [k, v] of Object.entries(e.base)) if (look.base[k] !== v) own[k] = v;
  for (const k of Object.keys(look.base)) if (!(k in e.base)) { if (/^(margin|top|left|right|bottom)/.test(k)) own[k] = 'auto'; else if (/shadow/.test(k)) own[k] = 'none'; else return null; }
  if (!top && Object.keys(own).length) return null;
  if (look.holds) return own;
  const a = elements(e), b = elements(look);
  if (a.length !== b.length || a.some((c, i) => changes(c, b[i], {}, false) === null)) return null;
  return own;
}
const holder = (e, look) => (look.holds ? e : elements(look).map((c, i) => elements(e)[i] && holder(elements(e)[i], c)).find(Boolean) ?? null);

function layers(roots, linked) {
  const node = (e, inside) => {
    if (typeof e === 'string') return { t: 'text', text: e };
    if (e.use && linked) {
      const { atom, props } = e.use, look = atom.look(props);
      const styles = changes(e, look, atom.texts);
      if (styles) {
        const at = atom.slot && e.use.kids ? holder(e, look) : null;
        const kids = at ? at.children.map((c) => node(c, true)) : null;
        const set = {};
        for (const a of atom.axes) if (props[a.name] !== a.value) set[a.name] = props[a.name];
        for (const [k, v] of Object.entries(atom.texts)) if (props[k] !== v) set[k] = props[k];
        state.touched?.add(atom);
        if (kids?.length && kids.every((k) => k.t === 'text')) atom.worded = true;
        if (kids?.some((k) => k.t === 'el') && !atom.fallback && !kids.some(function hard(k) { return k.t === 'use' || k.states?.length || k.children?.some(hard); })) atom.fallback = kids;
        // A component that opens something says so on its own layer.
        const plain = cleanAttrs(look), wired = Object.fromEntries(Object.entries(cleanAttrs(e)).filter(([k, v]) => (WIRES.test(k) || k === 'role' || k === 'aria-expanded') && plain[k] !== v));
        return { t: 'use', symbol: atom.symbol, item: atom.item, own: !!atom.file.own, attrs: wired, props: set, styles: collapse(styles), children: kids };
      }
    }
    const slot = slotOf(e);
    return { t: 'el', tag: e.tag, svg: e.svg || undefined, name: slot ? words(slot) : e.tag === 'svg' && e.attrs['aria-label'] ? words(e.attrs['aria-label']) : undefined, attrs: cleanAttrs(e), styles: collapse(e.base), states: e.states.map((s) => ({ selector: s.selector, decls: collapse(s.decls) })), keep: e.classes.filter(keepClass), children: e.children.map((c) => node(c, inside)) };
  };
  return roots.map((r) => node(r, false));
}

/// Draws an element for the canvas. `loose` settles widths that need a parent to mean anything.
function compose(el, { open = false, linked = true, loose = true } = {}) {
  run.open = open;
  const roots = draw(el, { mark: linked });
  state.styles.both(roots.filter((r) => typeof r !== 'string'));
  const seen = roots.filter((r) => (typeof r === 'string' ? r.trim() : !gone(r)));
  if (!seen.some((r) => typeof r === 'string' || !shut(r))) return [];
  for (const r of seen) if (typeof r !== 'string') {
    if (loose && !shut(r)) {
      if (r.base['max-width'] === 'max-content') { delete r.base['max-width']; r.base.width = 'max-content'; }
      delete r.base.flex; delete r.base['flex-grow']; delete r.base['align-self'];
      if (/^\d+(\.\d+)?(%|vw)$/.test(r.base.width ?? '') || (r.base.width === undefined && r.base['max-width'] && /^\d/.test(r.base['max-width']) && !/inline/.test(r.base.display ?? ''))) r.base.width = /^\d+(\.\d+)?px$/.test(r.base['max-width'] ?? '') && parseFloat(r.base['max-width']) <= 1200 ? r.base['max-width'] : '360px';
      const field = (e) => elements(e).some((c) => (/^(input|textarea)$/.test(c.tag) && !/px$/.test(c.base.width ?? '')) || field(c));
      if (/^(fit-content|undefined)$/.test(String(r.base.width)) && field(r)) r.base.width = '320px';
      for (const k of ['height', 'min-height']) if (/^(100%|100vh|100svh|100dvh)$/.test(r.base[k] ?? '')) { delete r.base[k]; r.base['min-height'] = '320px'; }
      for (const s of ['top', 'left', 'right', 'bottom']) delete r.base[`margin-${s}`];
      if (r.base.position === 'absolute') { for (const k of ['position', 'top', 'left', 'right', 'bottom']) delete r.base[k]; }
    }
    r.base.color ??= 'var(--foreground)';
    r.base['line-height'] ??= '1.5';
    for (const s of r.states) if (s.decls.color === 'inherit') s.decls.color = 'var(--foreground)';
  }
  return layers(seen, linked);
}
const shut = (e) => 'hidden' in e.attrs;
const gone = (e) => shut(e) ? !e.panel : e.base.display === 'none' || (e.children.length === 0 && !Object.keys(e.base).length) || (/^(1px)$/.test(e.base.width ?? '') && e.base.height === '1px');

const shows = (nodes) => nodes.some((n) => !(n.attrs && 'hidden' in n.attrs) && (n.t === 'text' ? n.text.trim() : n.t === 'use' || n.svg || /^(img|input|textarea|hr)$/.test(n.tag) || shows(n.children)));
const count = (nodes) => nodes.reduce((n, c) => n + 1 + count(c.children ?? []), 0);

// ---- Examples ----------------------------------------------------------------------------------

/// A likely arrangement of a file's exports, when the kit ships no example of its own.
function arrange(name, exports) {
  const all = components(exports);
  const primary = all.find(([k]) => k === pascal(name)) ?? all[0];
  if (!primary) return null;
  const [root, Root] = primary, title = words(name);
  const part = (suffix) => exports[root + suffix];
  const some = (suffix, ...children) => { const P = part(suffix); return P ? h(P, { key: suffix, ...(suffix === 'Item' || suffix === 'Trigger' || suffix === 'Content' ? { value: 'one' } : {}) }, ...children) : null; };
  const header = part('Header') ? some('Header', some('Title', title), some('Description', 'A short description.')) : [some('Title', title), some('Description', 'A short description.')];
  const items = part('Item') ? ['one', 'two', 'three'].map((v, i) => h(part('Item'), { key: v, value: v, id: v, index: i }, some('Trigger') ? [some('Trigger', `Item ${i + 1}`), some('Content', 'Content')] : `Item ${i + 1}`)) : null;
  const body = items ? (part('List') ? some('List', items) : part('Content') && part('Trigger') ? some('Content', items) : items) : part('Content') ? some('Content', part('Header') && part('Trigger') ? [header, 'Content'] : 'Content') : part('Body') ? some('Body', 'Content') : null;
  const kids = all.length > 1 ? [part('Trigger') && !items ? some('Trigger', title) : null, part('Header') && part('Trigger') ? null : header, body, some('Footer', 'Footer')].flat().filter(Boolean) : [];
  const Provider = exports[`${root}Provider`];
  const around = (el) => (Provider ? h(Provider, null, el) : el);
  return { full: around(h(Root, items ? { defaultValue: 'one' } : null, ...(kids.length ? kids : [title]))), bare: around(h(Root, null)) };
}

function examplesOf(item) {
  const own = [], shared = [];
  const wanted = (e) => e.type === 'registry:example' && (e.name === `${item.name}-demo` || e.name.startsWith(`${item.name}-`) || e.name === item.name);
  const better = (e) => state.names2.some((n) => n !== item.name && n.length > item.name.length && e.name.startsWith(n));
  for (const e of state.items.values()) if (wanted(e) && !better(e)) own.push(e);
  if (!own.length) for (const e of state.base.values()) if (wanted(e) && !better(e)) shared.push(e);
  const order = (e) => (e.name === `${item.name}-demo` ? 0 : 1);
  return [...own, ...shared].sort((a, b) => order(a) - order(b)).slice(0, 8);
}

function mainFile(item) {
  const code = files(item).filter((f) => isCode(f) && !/\.d\.ts$/.test(f.path) && !/\/(hooks|lib)\//.test(f.path));
  return code.find((f) => base(f.target ?? f.path) === item.name) ?? code.find((f) => base(f.path) === item.name) ?? code.find((f) => /tsx|jsx/.test(f.path)) ?? code[0];
}

// ---- The calls the app makes ---------------------------------------------------------------------

const triple = /^-?[\d.]+(deg)?\s+[\d.]+%\s+[\d.]+%(\s*\/\s*[\d.]+%?)?$/;
const colour = (v) => (triple.test(v.trim()) ? `hsl(${v.trim()})` : v.trim());

/// `kit`: { id, items, vars }; `base`: shadcn's items, which other kits build on.
async function open(kit, shared) {
  state.kit = kit; state.width = 1280;
  state.items = new Map(kit.items.map((i) => [i.name, i]));
  state.base = new Map((shared?.items ?? []).map((i) => [i.name, i]));
  state.byName = new Map(); state.modules.clear(); state.atoms.clear(); state.atomOf.clear();
  const add = (item, own) => { for (const f of files(item)) { f.own = own; f.item = item; f.sample = item.type === 'registry:example'; if (!isCode(f)) continue; const b = base(f.path) === 'index' ? f.path.split('/').slice(-2)[0] : base(f.path); (state.byName.get(b) ?? state.byName.set(b, []).get(b)).push(f); if (f.target && base(f.target) !== b) { const t = base(f.target); (state.byName.get(t) ?? state.byName.set(t, []).get(t)).push(f); } } };
  for (const i of state.items.values()) add(i, true);
  for (const i of state.base.values()) add(i, false);
  state.names2 = [...state.items.values()].filter((i) => i.type !== 'registry:example').map((i) => i.name);
  const vars = { light: { ...shared?.vars.light }, dark: { ...shared?.vars.dark }, theme: {} };
  const own = { light: { ...kit.vars?.light }, dark: { ...kit.vars?.dark } };
  const css = [kit.css], sheets = [];
  for (const i of state.items.values()) {
    for (const mode of ['light', 'dark']) for (const [k, v] of Object.entries(i.cssVars?.[mode] ?? {})) own[mode][k] ??= String(v);
    Object.assign(vars.theme, i.cssVars?.theme);
    if (i.css) css.push(i.css);
    for (const f of files(i)) if (/\.css$/.test(f.path)) sheets.push(f.content);
  }
  Object.assign(vars.theme, kit.vars?.theme);
  // A colour the kit gives its own value gets its own name, so two kits can share a design.
  const renamed = {};
  for (const mode of ['light', 'dark']) Object.assign(vars[mode], own[mode]);
  const seen = (from, k) => [from.light[k] ?? from.dark[k], from.dark[k] ?? from.light[k]].map((v) => String(v ?? '').trim()).join('\n');
  if (shared) for (const k of new Set([...Object.keys(own.light), ...Object.keys(own.dark)])) if (seen(vars, k) !== seen({ light: {}, dark: {}, ...shared.vars }, k)) renamed[k] = `${kit.id}-${k}`;
  state.renamed = renamed;
  state.names = new Set([...Object.keys(vars.light), ...Object.keys(vars.dark)]);
  state.styles = await designSystem({ vars, css: css.filter(Boolean), sheets });
  state.styles.use({ names: state.names });
  const tokens = {};
  for (const k of state.names) {
    const light = state.styles.value(colour(String(vars.light[k] ?? vars.dark[k])), {}), dark = vars.dark[k] === undefined ? undefined : state.styles.value(colour(String(vars.dark[k])), {});
    if (light) tokens[rename(k)] = { light: retoken(light), ...(dark ? { dark: retoken(dark) } : {}) };
  }
  state.tokens = tokens;
}

const rename = (k) => state.renamed[k] ?? k;
const retoken = (s) => s.replace(/var\(--([\w-]+)/g, (m, k) => (state.renamed[k] ? `var(--${state.renamed[k]}` : m));
const finish = (value) => JSON.parse(retoken(JSON.stringify(value)));

const publish = (atom) => {
  const { slot } = atom;
  if (atom.used && !atom.filled) atom.slot = false;
  const rest = Object.fromEntries(atom.axes.map((a) => [a.name, a.value]));
  try { return { fluid: atom.look(rest).base.width === '100%' || atom.look(rest).base['flex-wrap'] === 'wrap', symbol: atom.symbol, item: atom.item, own: !!atom.file.own, slot: atom.slot, props: [...atom.axes.map((a) => ({ name: a.name, options: a.options, default: a.value })), ...Object.entries(atom.texts).map(([k, v]) => ({ name: k, default: v }))], ...writeAtom(atom, atom.file.own ? state.kit.id.replace(/^(?=\d)/, 'kit-') : 'shadcn') }; } finally { atom.slot = slot; }
};

/// Forgets how the last component used the ones it shares, so each draws the same in any order.
function begin() {
  state.touched = new Set();
  state.styles.begin();
  for (const atom of state.atoms.values()) if (atom) Object.assign(atom, { used: false, filled: false, worded: false, fallback: null });
}

function component(name) {
  begin();
  const item = state.items.get(name);
  const file = mainFile(item);
  if (!file) throw new Error('It has no component source.');
  const exports = load(file);
  const all = components(exports);
  if (!all.length) throw new Error('It exports no component.');
  const examples = []; let why = null;
  const add = (title, make, open) => {
    try {
      const nodes = compose(make(), { open });
      if (!nodes.length || count(nodes) > 900) { why ??= new Error(nodes.length ? 'It draws too many layers.' : 'It draws nothing until it runs in a browser.'); return; }
      if (examples.length && !shows(nodes)) return;
      const key = JSON.stringify(nodes);
      if (!examples.some((e) => e.key === key)) examples.push({ name: title, nodes, key });
    } catch (e) { why ??= e; }
  };
  const overlay = OVERLAYS.test(name);
  for (const e of examplesOf(item)) {
    const f = files(e)[0];
    let Demo;
    try { const x = load(f); Demo = x.default ?? components(x)[0]?.[1]; } catch (err) { why ??= err; continue; }
    if (!Demo) continue;
    const named = words(e.name.slice(name.length + 1) || e.name);
    const title = e.name === `${name}-demo` ? 'Default' : named === 'Default' ? 'Primary' : named;
    if (overlay && examples.length < 2) {
      const modes = [['Open', true], ['Closed', false]];
      for (const [t, open] of CLOSED_FIRST.test(name) ? modes.reverse() : modes) add(title === 'Default' ? t : `${title} ${t.toLowerCase()}`, () => h(Demo), open);
    } else add(title, () => h(Demo), overlay);
  }
  if (!examples.length) {
    const guess = arrange(item.name, exports);
    if (guess) { add('Default', () => guess.full, true); if (!examples.length) add('Default', () => guess.bare, true); }
  }
  const primary = all.find(([k]) => k === pascal(base(file.path)))?.[1] ?? all[0][1];
  let atom = null;
  try { atom = atomFor(primary); } catch { atom = null; }
  if (!atom && !examples.length) throw why ?? new Error('It draws nothing until it runs in a browser.');
  const own = atom ? publish(atom) : null;
  const title = item.title && !/^[a-z-]+$/.test(item.title) ? item.title : words(name);
  for (const { nodes } of examples) if (nodes.length === 1 && nodes[0].t === 'el') nodes[0].name ??= title;
  return finish({
    name, title, description: item.description ?? '', group: groupOf(name), exports: all.map(([k]) => k),
    atom: own, uses: [...state.touched].filter((a) => a !== atom).map(publish), examples: examples.map(({ key, ...e }) => e),
  });
}

function catalogue() {
  const items = [...state.items.values()].filter((i) => mainFile(i));
  const pick = (re) => items.filter((i) => re.test(i.type) && !/^(use-|index$|utils$|style$|direction$|icons$|theme-)/.test(i.name));
  let list = pick(/^registry:ui$/);
  if (!list.length) list = pick(/^registry:component$/);
  if (!list.length) list = pick(/^registry:(block|item)$/);
  return list.map((i) => i.name);
}

const exportsOf = () => {
  if (state.exports) return state.exports;
  const map = new Map();
  for (const [source, own] of [[state.items, true], [state.base, false]]) for (const item of source.values()) {
    if (item.type === 'registry:example') continue;
    for (const f of files(item)) if (isCode(f)) {
      const names = [...[...f.content.matchAll(/export\s*\{([^}]*)\}/g)].flatMap((m) => m[1].split(',').map((x) => x.trim().split(/\s+as\s+/).pop().trim())), ...[...f.content.matchAll(/export\s+(?:default\s+)?(?:async\s+)?(?:function|const|class)\s+(\w+)/g)].map((m) => m[1])];
      for (const n of names) if (/^[A-Z][A-Za-z0-9]*$/.test(n) && !map.has(n)) map.set(n, f);
    }
  }
  return (state.exports = map);
};

/// Draws JSX an agent wrote with the kit's components.
function jsx({ code, width, open = false, loose = false }) {
  state.width = width ?? 1280; begin();
  const known = exportsOf();
  const whole = /^\s*(import|export)\s/m.test(code);
  const scope = {};
  if (!whole) for (const [, name] of code.matchAll(/<([A-Z][A-Za-z0-9]*)/g)) {
    if (name in scope || name === 'Fragment') continue;
    const f = known.get(name);
    if (f) { scope[name] = load(f)[name]; if (!scope[name]) throw new Error(`<${name}> could not be loaded.`); continue; }
    const id = kebab(name.replace(/Icon$/, ''));
    if (globalThis.__icon?.('lucide', id)?.name === id) { scope[name] = packageFor('lucide-react')[name]; continue; }
    const near = [...known.keys()].filter((k) => k.toLowerCase().includes(name.toLowerCase().slice(0, 5))).slice(0, 8);
    throw new Error(`This kit has no <${name}>.${near.length ? ` Close names: ${near.join(', ')}.` : ' Read listUiKits for its components.'}`);
  }
  const file = { path: 'app/design.tsx', content: whole ? code : `export default function Design() { return (<>${code}</>) }`, own: true, sample: true };
  if (!whole) file.content = `const { ${Object.keys(scope).join(', ')} } = require('sheet:scope');\n${file.content}`;
  const kept = fixedScope.value; fixedScope.value = scope;
  let exports;
  try { exports = loadScoped(file); } finally { fixedScope.value = kept; }
  const View = exports.default ?? components(exports)[0]?.[1];
  if (!View) throw new Error('Export the component to draw, or pass plain JSX.');
  const nodes = compose(h(View), { open, loose });
  if (!nodes.length) throw new Error('This JSX draws nothing. If it is an overlay such as a dialog, pass open: true.');
  return finish({ nodes, uses: [...state.touched].map(publish) });
}
const fixedScope = { value: {} };
function loadScoped(file) {
  const code = transform(file.content, { transforms: ['typescript', 'jsx', 'imports'], production: true, jsxPragma: '__h', jsxFragmentPragma: '__F' }).code;
  const module = { exports: {} };
  const need = (id) => {
    if (id === 'sheet:scope') return fixedScope.value;
    if (/^[@~#.]\/?/.test(id) && !/^@[\w-]+\/[\w-]+/.test(id) || /\/(ui|components)\//.test(id)) { const f = resolve(file, id); if (f) return load(f); if (/utils|cn$/.test(id)) return packageFor('cn'); }
    return packageFor(id);
  };
  new Function('require', 'module', 'exports', '__h', '__F', 'React', code)(need, module, module.exports, h, React.Fragment, React);
  return module.exports;
}

globalThis.SheetKit = { open, catalogue, component, jsx, tokens: () => state.tokens };
