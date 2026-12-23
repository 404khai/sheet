// Runs one Paper component and returns what it draws as JSON. Evaluates to
// `(request) => string`; see `script.rs` for the request.
(() => {
  'use strict';
  const Fragment = Symbol('Fragment');
  const drawn = new WeakSet();
  const keysOf = new WeakMap();
  const isNode = (value) => typeof value === 'object' && value !== null && drawn.has(value);
  const track = (node, keys = []) => {
    drawn.add(node);
    keysOf.set(node, keys);
    return node;
  };

  // Children as React reads them: nested lists flattened, neighbouring text joined.
  function flat(value, out = []) {
    if (value === null || value === undefined || typeof value === 'boolean') return out;
    if (typeof value === 'string' || typeof value === 'number') {
      const last = out.at(-1);
      if (last?.type === 'text') out[out.length - 1] = { type: 'text', value: last.value + value };
      else out.push({ type: 'text', value: String(value) });
    } else if (Array.isArray(value)) {
      for (const item of value) flat(item, out);
    } else if (value.type === 'text') {
      flat(value.value, out);
    } else if (!isNode(value)) {
      throw new TypeError('An object can’t be drawn');
    } else if (value.type === 'fragment') {
      flat(value.children, out);
    } else {
      out.push(value);
    }
    return out;
  }

  const keyText = (key) => (typeof key === 'string' || typeof key === 'number' ? String(key) : null);

  function keyed(value, key) {
    if (Array.isArray(value)) return value.map((item) => keyed(item, key));
    if (!isNode(value)) return value;
    if (value.type === 'fragment') return track({ type: 'fragment', children: value.children.map((child) => keyed(child, key)) });
    return 'id' in value ? track({ ...value }, [key, ...keysOf.get(value)]) : value;
  }

  // Props that can be written down; functions and cycles are dropped.
  function plain(value, above = []) {
    if (typeof value === 'number') return Number.isFinite(value) ? value : null;
    if (value === null || typeof value === 'string' || typeof value === 'boolean' || isNode(value)) return value;
    if (typeof value !== 'object' || above.includes(value)) return undefined;
    const inside = [...above, value];
    if (Array.isArray(value)) return value.map((item) => plain(item, inside) ?? null);
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, plain(item, inside)]).filter(([, item]) => item !== undefined));
  }

  // Layers handed in through a slot come back as nodes.
  function revive(value) {
    if (Array.isArray(value)) return value.map(revive);
    if (typeof value !== 'object' || value === null) return value;
    const copy = Object.fromEntries(Object.entries(value).map(([key, item]) => [key, revive(item)]));
    return ['host', 'instance', 'slot', 'layer'].includes(value.type) ? track(copy) : copy;
  }

  const escaped = (key) => key.replace(/[%@[./:"\\]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

  // Every layer's id: its place in the code, the list keys around it, then a count for repeats.
  function numbered(nodes) {
    const used = new Map();
    const unique = (id) => {
      let count = used.get(id);
      if (count === undefined) {
        used.set(id, 1);
        return id;
      }
      while (used.has(`${id}[${count}]`)) count++;
      used.set(id, count + 1);
      used.set(`${id}[${count}]`, 1);
      return `${id}[${count}]`;
    };
    const prop = (value, around) => {
      if (Array.isArray(value)) return value.map((item) => prop(item, around));
      if (isNode(value)) return value.type === 'fragment' ? flat(value).map((child) => node(child, around)) : node(value, around);
      if (typeof value !== 'object' || value === null) return value;
      return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, prop(item, around)]));
    };
    const node = (value, around) => {
      if (value.type === 'text' || value.type === 'layer') return value;
      if (value.type === 'slot') {
        const inside = around.startsWith('[slot-') ? around : value.filled ? `[slot-${escaped(value.name)}]` : '';
        return { ...value, children: value.children.map((child) => node(child, inside)) };
      }
      const inside = around + keysOf.get(value).map((key) => `@${escaped(key)}`).join('');
      const id = unique(value.id + inside);
      return { ...value, id, props: prop(value.props, inside), children: value.children.map((child) => node(child, inside)) };
    };
    return nodes.map((child) => node(child, ''));
  }

  // The same numbers on every run.
  function random(seed) {
    let state = 2166136261;
    for (const c of seed) state = Math.imul(state ^ c.charCodeAt(0), 16777619);
    return () => {
      state = (state + 1831565813) | 0;
      let mixed = Math.imul(state ^ (state >>> 15), state | 1);
      mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
      return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
    };
  }

  const RealDate = Date;
  function clock(now) {
    class FixedDate extends RealDate {
      constructor(...args) {
        if (args.length) super(...args);
        else super(now);
      }
      static now() {
        return now;
      }
    }
    return new Proxy(FixedDate, { apply: () => new FixedDate().toString() });
  }

  // Number and date formats. Numbers know the separators of common languages; dates are English.
  const SEPARATORS = { de: '.,', es: '.,', it: '.,', nl: '.,', pt: '.,', da: '.,', tr: '.,', id: '.,', fr: '\u202f,', pl: '\u00a0,', cs: '\u00a0,', sk: '\u00a0,', uk: '\u00a0,', ru: '\u00a0,', sv: '\u00a0,', nb: '\u00a0,', fi: '\u00a0,', hu: '\u00a0,' };
  const SYMBOLS = { USD: '$', EUR: '€', GBP: '£', JPY: '¥', PLN: 'zł', INR: '₹', KRW: '₩', BRL: 'R$', CNY: 'CN¥', AUD: 'A$', CAD: 'CA$', CHF: 'CHF', CZK: 'Kč', SEK: 'kr', NOK: 'kr', DKK: 'kr' };
  const language = (locale) => String((Array.isArray(locale) ? locale[0] : locale) ?? 'en').slice(0, 2).toLowerCase();
  function formatNumber(value, locale, options = {}) {
    if (typeof value !== 'bigint') value = Number(value);
    if (Number.isNaN(value)) return 'NaN';
    const european = SEPARATORS[language(locale)];
    const [group, point] = european ?? ',.';
    const money = options.style === 'currency';
    const none = ['JPY', 'KRW'].includes(options.currency);
    const compact = options.notation === 'compact';
    let size = Number(value < 0 ? -value : value);
    let unit = '';
    if (options.style === 'percent') size *= 100;
    if (compact) {
      for (const [limit, letter] of [[1e12, 'T'], [1e9, 'B'], [1e6, 'M'], [1e3, 'K']]) {
        if (size >= limit) {
          size /= limit;
          unit = letter;
          break;
        }
      }
    }
    const usual = money && !none && !compact ? 2 : 0;
    const least = options.minimumFractionDigits ?? Math.min(usual, options.maximumFractionDigits ?? usual);
    const most = Math.max(least, options.maximumFractionDigits ?? (money ? usual : options.style === 'percent' ? 0 : compact ? (size < 100 ? 1 : 0) : 3));
    let digits;
    if (size === Infinity) digits = '∞';
    else {
      const scaled = options.maximumSignificantDigits ? Number(size.toPrecision(options.maximumSignificantDigits)) : size;
      let [whole, part = ''] = (options.maximumSignificantDigits ? String(scaled) : scaled.toFixed(Math.min(most, 20))).split('.');
      while (part.length > least && part.endsWith('0')) part = part.slice(0, -1);
      whole = whole.padStart(options.minimumIntegerDigits ?? 1, '0');
      if (options.useGrouping !== false && !(['pl', 'es', 'pt'].includes(language(locale)) && whole.length < 5)) whole = whole.replace(/\B(?=(\d{3})+$)/g, group);
      digits = part ? whole + point + part : whole;
    }
    digits += unit;
    const symbol = options.currencyDisplay === 'code' ? `${options.currency}\u00a0` : (SYMBOLS[options.currency] ?? `${options.currency}\u00a0`);
    if (money) digits = european ? `${digits}\u00a0${symbol.trim()}` : symbol + digits;
    if (options.style === 'percent') digits += european ? '\u00a0%' : '%';
    if (options.style === 'unit') digits += ` ${options.unit}`;
    const sign = value < 0 || Object.is(value, -0) ? '-' : ['always', 'exceptZero'].includes(options.signDisplay) && (value > 0 || options.signDisplay === 'always') ? '+' : '';
    return options.signDisplay === 'never' ? digits : sign + digits;
  }

  const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
  const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
  const STYLES = { full: { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }, long: { month: 'long', day: 'numeric', year: 'numeric' }, medium: { month: 'short', day: 'numeric', year: 'numeric' }, short: { month: 'numeric', day: 'numeric', year: '2-digit' } };
  const DATE_PARTS = ['weekday', 'year', 'month', 'day'];
  const TIME_PARTS = ['hour', 'minute', 'second'];
  function formatDate(date, options = {}, usual = DATE_PARTS.slice(1)) {
    const time = date.getTime();
    if (Number.isNaN(time)) return 'Invalid Date';
    let o = { ...options };
    if (o.dateStyle || o.timeStyle) o = { ...o, ...STYLES[o.dateStyle], ...(o.timeStyle && { hour: 'numeric', minute: '2-digit', ...(o.timeStyle !== 'short' && { second: '2-digit' }) }) };
    else if (![...DATE_PARTS, ...TIME_PARTS].some((part) => o[part])) for (const part of usual) o[part] = 'numeric';
    const two = (n, style) => (style === '2-digit' ? String(n % 100).padStart(2, '0') : String(n));
    const named = (names, n, style) => (style === 'long' ? names[n] : style === 'narrow' ? names[n][0] : names[n].slice(0, 3));
    const day = o.day && two(date.getUTCDate(), o.day);
    const year = o.year && two(date.getUTCFullYear(), o.year);
    const weekday = o.weekday && named(DAYS, date.getUTCDay(), o.weekday);
    let text;
    if (o.month && !['numeric', '2-digit'].includes(o.month)) {
      const start = [named(MONTHS, date.getUTCMonth(), o.month), day].filter(Boolean).join(' ');
      text = [weekday, year && !day ? `${start} ${year}` : start, day && year].filter(Boolean).join(', ');
    } else {
      text = [weekday, [o.month && two(date.getUTCMonth() + 1, o.month), day, year].filter(Boolean).join('/')].filter(Boolean).join(', ');
    }
    if (!o.hour && !o.minute && !o.second) return text;
    const half = o.hour && !(o.hour12 === false || ['h23', 'h24'].includes(o.hourCycle));
    const hours = date.getUTCHours();
    const parts = [
      o.hour && two(half ? hours % 12 || 12 : hours, half ? o.hour : '2-digit'),
      o.minute && two(date.getUTCMinutes(), o.hour ? '2-digit' : o.minute),
      o.second && two(date.getUTCSeconds(), o.minute ? '2-digit' : o.second),
    ];
    const at = parts.filter(Boolean).join(':') + (half ? `\u202f${hours < 12 ? 'AM' : 'PM'}` : '');
    return [text, at].filter(Boolean).join(o.dateStyle === 'full' || o.dateStyle === 'long' ? ' at ' : ', ');
  }

  const hidden = (target, methods) => {
    for (const [name, value] of Object.entries(methods)) Object.defineProperty(target, name, { value, writable: true, configurable: true });
  };
  hidden(Number.prototype, { toLocaleString(locale, options) { return formatNumber(this, locale, options); } });
  hidden(BigInt.prototype, { toLocaleString(locale, options) { return formatNumber(BigInt(this), locale, options); } });
  hidden(RealDate.prototype, {
    toLocaleString(_, options) { return formatDate(this, options, [...DATE_PARTS.slice(1), ...TIME_PARTS]); },
    toLocaleDateString(_, options) { return formatDate(this, options); },
    toLocaleTimeString(_, options) { return formatDate(this, options, TIME_PARTS); },
  });
  function formatter(format) {
    return function Format(locale, options) {
      return { format: (value) => format(value, locale, options), formatToParts: (value) => [{ type: 'literal', value: format(value, locale, options) }], resolvedOptions: () => ({ locale: locale ?? 'en-US', timeZone: 'UTC', ...options }) };
    };
  }
  function formats() {
    const plural = (value, _, options) => {
      if (options?.type !== 'ordinal') return value === 1 ? 'one' : 'other';
      const teen = value % 100 > 10 && value % 100 < 14;
      return (!teen && { 1: 'one', 2: 'two', 3: 'few' }[value % 10]) || 'other';
    };
    return {
      NumberFormat: formatter(formatNumber),
      DateTimeFormat: formatter((value, _, options) => formatDate(new RealDate(value ?? Date.now()), options)),
      ListFormat: formatter((items, _, options) => {
        const list = [...items];
        const word = options?.type === 'disjunction' ? 'or' : 'and';
        if (list.length < 3) return list.join(` ${word} `);
        return `${list.slice(0, -1).join(', ')}, ${word} ${list.at(-1)}`;
      }),
      PluralRules: function PluralRules(locale, options) {
        return { select: (value) => plural(value, locale, options) };
      },
    };
  }

  // Built-ins that could fill the memory in a single call.
  const LIMIT = 1_000_000;
  const within = (size) => {
    if (size > LIMIT) throw new RangeError('Too large');
  };
  for (const name of ['padStart', 'padEnd', 'repeat']) {
    const real = String.prototype[name];
    hidden(String.prototype, { [name](count, ...rest) {
      within(name === 'repeat' ? count * this.length : count);
      return real.call(this, count, ...rest);
    } });
  }
  for (const name of ['fill', 'keys', 'values', 'entries', Symbol.iterator, 'includes', 'indexOf', 'find', 'findIndex', 'toSorted', 'toReversed']) {
    const real = Array.prototype[name];
    Object.defineProperty(Array.prototype, name, { value(...args) {
      within(this.length);
      return real.apply(this, args);
    }, writable: true, configurable: true });
  }
  // Joining reads each item once, as the built-in does, and stops before the text gets too long.
  const joinText = Array.prototype.join;
  const joining = [];
  function join(separator) {
    within(this.length);
    if (joining.includes(this)) return '';
    joining.push(this);
    try {
      const between = separator === undefined ? ',' : `${separator}`;
      const parts = [];
      let size = 0;
      for (let i = 0; i < this.length; i++) {
        const item = this[i];
        const text = item === null || item === undefined ? '' : `${item}`;
        size += text.length + (i ? between.length : 0);
        within(size);
        parts.push(text);
      }
      return joinText.call(parts, between);
    } finally {
      joining.pop();
    }
  }
  hidden(Array.prototype, { join });
  hidden(Object.getPrototypeOf(Uint8Array.prototype), { join });
  const arrayFrom = Array.from;
  hidden(Array, { from(source, ...rest) {
    within(source?.length ?? 0);
    return arrayFrom.call(Array, source, ...rest);
  } });

  return ({ code, component, imports, tokens, props, slots, instance, seed, now }) => {
    Math.random = random(`${seed}:${instance}`);
    globalThis.Date = clock(now);
    globalThis.Intl = formats();
    let self;

    const slot = (name, value, filled, index) => track({ type: 'slot', name, filled, index, children: flat(value) });
    const element = (tag, given, ...children) => {
      const all = { ...given };
      if (children.length) all.children = children.length === 1 ? children[0] : children;
      if (tag === Fragment) return track({ type: 'fragment', children: flat(all.children) });
      if (tag === self) tag = { $component: component };
      if (typeof tag === 'function') {
        const { $id, key, ...rest } = all;
        const result = tag(rest);
        return keyText(key) === null ? result : keyed(result, keyText(key));
      }
      const { $id, key, children: inside, 'layer-name': label, ...rest } = all;
      const keys = keyText(key) === null ? [] : [keyText(key)];
      const name = typeof label === 'string' && label !== '' ? label : undefined;
      const base = { id: String($id), label: name, children: flat(inside) };
      if (typeof tag === 'string') return track({ type: 'host', tag, props: plain(rest), ...base }, keys);
      if (typeof tag?.$component !== 'string') throw new TypeError('Not a component');
      return track({ type: 'instance', component: tag.$component, emptied: inside !== undefined && base.children.length === 0, props: plain(rest), ...base }, keys);
    };
    // A slot's own content, drawn while nothing fills it.
    const fallback = (name, multiple, value) => (multiple ? (Array.isArray(value) ? value : [value]).map((item, i) => slot(name, item, false, i)) : slot(name, value, false));

    const given = {};
    for (const [name, value] of Object.entries(props)) {
      if (!Array.isArray(value?.$layers)) {
        given[name] = value;
        continue;
      }
      const layers = revive(value.$layers);
      given[name] = slots[name] ? layers.map((layer, i) => slot(name, layer, true, i)) : slot(name, layers, true);
    }
    const module = {};
    new Function('exports', '$j', '$f', '$s', '$p', '$i', '$t', `"use strict";${code}`)(
      module, element, Fragment, fallback, (_, value) => value, imports.map((id) => ({ $component: id })), Object.freeze(tokens));
    self = module.default;
    return JSON.stringify(numbered(flat(self(given))));
  };
})()
