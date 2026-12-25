// Selectors against a rendered tree, enough for what Tailwind writes. `&` names one element.

const DYNAMIC = /^(hover|focus|focus-visible|focus-within|active)$/;
const NEVER = /^(visited|target|placeholder-shown|invalid|user-invalid|autofill|fullscreen|popover-open|-moz-.*|-webkit-.*)$/;

export const split = (s, sep) => {
  const out = []; let depth = 0, from = 0, quote = '';
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === '\\') { i++; continue; }
    if (quote) { if (c === quote) quote = ''; continue; }
    if (c === '"' || c === "'") quote = c;
    else if (c === '(' || c === '[') depth++;
    else if (c === ')' || c === ']') depth--;
    else if (c === sep && depth === 0) { out.push(s.slice(from, i)); from = i + 1; }
  }
  out.push(s.slice(from));
  return out;
};

const cache = new Map();
export function parse(source) {
  if (cache.has(source)) return cache.get(source);
  const list = split(source, ',').map((s) => complex(s.trim()));
  cache.set(source, list);
  return list;
}

const relatives = new Map();
/// The selectors inside `:has()`, each reaching out from the element that has them.
function relative(source) {
  if (!relatives.has(source)) relatives.set(source, split(source, ',').map((s) => complex(s.trim())).filter(Boolean).map((list) => {
    if (list[0].compound.scope) return list;
    const [first, ...rest] = list;
    return [{ compound: { scope: true, tests: [] }, link: null }, { ...first, link: ' ' }, ...rest];
  }).filter((list) => list.length > 1));
  return relatives.get(source);
}

const ident = (s, i) => {
  let out = '';
  while (i < s.length) {
    if (s[i] === '\\') { out += s[i + 1]; i += 2; }
    else if (/[\w-]|[^\x00-\x7f]/.test(s[i])) out += s[i++];
    else break;
  }
  return [out, i];
};

function complex(s) {
  const parts = []; let i = 0, link = null;
  while (i < s.length) {
    const c = { tag: null, self: false, tests: [] };
    const start = i;
    if (s[i] === '*') i++;
    else { const [t, n] = ident(s, i); if (t) { c.tag = t.toLowerCase(); i = n; } }
    for (;;) {
      if (s[i] === '&') { c.self = true; i++; }
      else if (s[i] === '.') { const [n, e] = ident(s, i + 1); c.tests.push({ kind: 'class', name: n }); i = e; }
      else if (s[i] === '#') { const [n, e] = ident(s, i + 1); c.tests.push({ kind: 'attr', name: 'id', op: '=', value: n }); i = e; }
      else if (s[i] === '[') {
        let e = i + 1, q = '';
        for (; e < s.length && (q || s[e] !== ']'); e++) { if (q) { if (s[e] === q) q = ''; } else if (s[e] === '"' || s[e] === "'") q = s[e]; }
        const m = /^\s*([\w:\\-]+)\s*(?:([~|^$*]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\s\]]+))\s*[is]?)?\s*$/.exec(s.slice(i + 1, e));
        c.tests.push(m ? { kind: 'attr', name: m[1].replace(/\\/g, ''), op: m[2], value: m[3] ?? m[4] ?? m[5] } : { kind: 'never' });
        i = e + 1;
      } else if (s[i] === ':') {
        if (s[i + 1] === ':') { c.tests.push({ kind: 'element', name: s.slice(i + 2) }); i = s.length; break; }
        const [name, e] = ident(s, i + 1);
        let arg = null; i = e;
        if (s[i] === '(') { let d = 1, f = i + 1; while (f < s.length && d) { if (s[f] === '(') d++; else if (s[f] === ')') d--; f++; } arg = s.slice(i + 1, f - 1); i = f; }
        c.tests.push({ kind: 'pseudo', name, arg });
      } else break;
    }
    if (i === start) { if (!parts.length && /[>+~]/.test(s[i])) { link = s[i++]; while (s[i] === ' ') i++; parts.push({ compound: { scope: true, tests: [] }, link: null }); continue; } return null; }
    parts.push({ compound: c, link });
    const ws = /\s/.test(s[i] ?? ''); while (/\s/.test(s[i] ?? '')) i++;
    if (/[>+~]/.test(s[i] ?? '')) { link = s[i++]; while (/\s/.test(s[i] ?? '')) i++; } else if (ws) link = ' ';
  }
  return parts.length ? parts : null;
}

const elements = (e) => (e ? e.$elements ?? e.children.filter((c) => typeof c !== 'string') : []);
/// Remembers which elements `e` holds and where each one sits, for the many selectors that ask.
export const index = (e) => { e.$elements = e.children.filter((c) => typeof c !== 'string'); e.$elements.forEach((c, i) => { c.$at = i; }); };
const place = (sibs, e) => e.$at ?? sibs.indexOf(e);
const all = (e, f) => elements(e).some((c) => f(c) || all(c, f));

/// `o.dynamic` answers whether a state such as `:hover` holds.
function test(t, e, o) {
  const attr = (n) => (n === 'class' ? e.classes.join(' ') : e.attrs[n]);
  switch (t.kind) {
    case 'class': return e.classes.includes(t.name);
    case 'attr': {
      const v = attr(t.name);
      if (v === undefined) return false;
      switch (t.op) {
        case undefined: return true;
        case '=': return v === t.value;
        case '~=': return v.split(/\s+/).includes(t.value);
        case '^=': return v.startsWith(t.value);
        case '$=': return v.endsWith(t.value);
        case '*=': return v.includes(t.value);
        default: return v === t.value || v.startsWith(t.value + '-');
      }
    }
    case 'pseudo': {
      if (DYNAMIC.test(t.name)) return o.dynamic(t.name, e);
      if (NEVER.test(t.name)) return false;
      if (t.name === 'is' || t.name === 'where') return matchesAny(t.arg, e, o);
      if (t.name === 'not') return !matchesAny(t.arg, e, o);
      const sibs = elements(e.parent), at = place(sibs, e);
      const nth = (n) => {
        const a = t.arg.trim();
        if (a === 'odd') return n % 2 === 1;
        if (a === 'even') return n % 2 === 0;
        const m = /^([+-]?\d*)n\s*(?:([+-])\s*(\d+))?$/.exec(a);
        if (!m) return n === +a;
        const k = m[1] === '' || m[1] === '+' ? 1 : m[1] === '-' ? -1 : +m[1], b = m[3] ? +(m[2] + m[3]) : 0;
        return k === 0 ? n === b : (n - b) / k >= 0 && Number.isInteger((n - b) / k);
      };
      switch (t.name) {
        case 'has': return relative(t.arg).some((list) => all(/[+~]/.test(list[1].link) ? e.parent : e, (c) => matchComplex(list, c, { ...o, scope: e })));
        case 'first-child': return at <= 0;
        case 'last-child': return at === sibs.length - 1;
        case 'only-child': return sibs.length <= 1;
        case 'first-of-type': return sibs.find((s) => s.tag === e.tag) === e;
        case 'last-of-type': return sibs.filter((s) => s.tag === e.tag).pop() === e;
        case 'nth-child': return nth(at + 1);
        case 'nth-last-child': return nth(sibs.length - at);
        case 'empty': return e.children.length === 0;
        case 'disabled': return 'disabled' in e.attrs;
        case 'enabled': return !('disabled' in e.attrs);
        case 'checked': return 'checked' in e.attrs;
        case 'required': return 'required' in e.attrs;
        case 'read-only': return !/^(input|textarea)$/.test(e.tag) || 'readonly' in e.attrs;
        case 'root': return false;
        default: return false;
      }
    }
    default: return false;
  }
}

const matchCompound = (c, e, o) => {
  if (c.scope) return e === o.scope;
  if (c.self && e !== o.self) return false;
  if (c.tag && c.tag !== e.tag.toLowerCase()) return false;
  return c.tests.every((t) => test(t, e, o));
};

function matchComplex(parts, e, o, i = parts.length - 1) {
  if (!e || !matchCompound(parts[i].compound, e, o)) return false;
  if (i === 0) return true;
  const before = (n) => matchComplex(parts, n, o, i - 1);
  switch (parts[i].link) {
    case '>': return !!e.parent && before(e.parent);
    case '+': case '~': {
      const sibs = elements(e.parent), at = place(sibs, e);
      return parts[i].link === '+' ? at > 0 && before(sibs[at - 1]) : sibs.slice(0, Math.max(at, 0)).some(before);
    }
    default: { for (let p = e.parent; p; p = p.parent) if (before(p)) return true; return false; }
  }
}

const matchesAny = (source, e, o) => (source === '&' ? e === o.self : parse(source).some((p) => p && matchComplex(p, e, o)));
export const matches = matchesAny;

/// Whether the element a selector styles is `&` itself, and the states it waits for.
export function describe(source) {
  const states = new Set(); let subject = true, element = false;
  const walk = (src, top) => parse(src).forEach((p) => {
    if (!p) return;
    p.forEach(({ compound }, i) => {
      const last = i === p.length - 1;
      if (top && last && !compound.self && !compound.tests.some((t) => t.kind === 'pseudo' && /^(is|where)$/.test(t.name) && t.arg.includes('&'))) subject = false;
      for (const t of compound.tests) {
        if (t.kind === 'element') element = t.name;
        if (t.kind !== 'pseudo') continue;
        if (DYNAMIC.test(t.name)) states.add(t.name);
        if (t.arg && /^(is|where|not|has)$/.test(t.name)) walk(t.arg, top && last && /^(is|where)$/.test(t.name) && t.arg.includes('&'));
      }
    });
  });
  walk(source, true);
  // Without a sibling combinator, only what is inside `&` can be meant besides itself.
  return { subject, element, states: [...states], beside: /[+~]/.test(source) };
}

export function specificity(source) {
  let best = 0;
  for (const p of parse(source)) {
    if (!p) continue;
    let n = 0;
    for (const { compound: c } of p) {
      if (c.self) n += 100;
      if (c.tag) n += 1;
      for (const t of c.tests) {
        if (t.kind === 'pseudo' && t.name === 'where') continue;
        n += t.kind === 'pseudo' && /^(is|not|has)$/.test(t.name) ? specificity(t.arg) : 100;
      }
    }
    best = Math.max(best, n);
  }
  return best;
}
