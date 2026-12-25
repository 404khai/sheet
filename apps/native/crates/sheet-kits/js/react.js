// The part of React a kit needs to describe one still frame: elements, hooks at their first
// value, context, refs. Nothing updates.

export const Fragment = Symbol.for('fragment');
const ELEMENT = Symbol.for('element');

export const isValidElement = (v) => !!v && v.$$typeof === ELEMENT;

export function createElement(type, props, ...children) {
  const { key = null, ...rest } = props ?? {};
  if (type?.defaultProps) for (const k in type.defaultProps) rest[k] ??= type.defaultProps[k];
  if (children.length) rest.children = children.length === 1 ? children[0] : children;
  return { $$typeof: ELEMENT, type, key, props: rest };
}

export const cloneElement = (el, props, ...children) => {
  const next = { ...el.props, ...props };
  if (children.length) next.children = children.length === 1 ? children[0] : children;
  return { ...el, key: props?.key ?? el.key, props: next };
};

const contexts = [];
/// Runs `f` as if nothing were around it, though it is called while something draws.
export function apart(f) {
  const kept = contexts.map((c) => c.stack);
  for (const c of contexts) c.stack = [];
  try { return f(); } finally { contexts.forEach((c, i) => { c.stack = kept[i] ?? []; }); }
}
export function createContext(value) {
  const context = { value, stack: [] };
  contexts.push(context);
  context.Provider = { $$provider: context };
  context.Consumer = ({ children }) => children(useContext(context));
  return context;
}
export const useContext = (c) => (c?.stack?.length ? c.stack[c.stack.length - 1] : c?.value);

const flat = (children, out = []) => {
  if (Array.isArray(children)) children.forEach((c) => flat(c, out));
  else if (children !== undefined && children !== null && typeof children !== 'boolean') out.push(children);
  return out;
};
export const Children = {
  toArray: (c) => flat(c),
  map: (c, f) => (c == null ? c : flat(c).map((x, i) => f(x, i))),
  forEach: (c, f) => flat(c).forEach((x, i) => f(x, i)),
  count: (c) => flat(c).length,
  only: (c) => flat(c)[0],
};

let ids = 0, drawn = 0;
/// Far more than a design should hold of one component, and little enough to draw at once.
const MOST = 4000;
export const resetIds = () => { ids = 0; drawn = 0; };
const nothing = () => {};
const first = (v) => (typeof v === 'function' ? v() : v);
export const useState = (v) => [first(v), nothing];
export const useReducer = (_, v, init) => [init ? init(v) : v, nothing];
export const useRef = (v) => ({ current: v ?? null });
export const useMemo = (f) => f();
export const useCallback = (f) => f;
export const useId = () => `kit-${++ids}`;
export const useEffect = nothing;
export const useLayoutEffect = nothing;
export const useInsertionEffect = nothing;
export const useImperativeHandle = nothing;
export const useDebugValue = nothing;
export const useDeferredValue = (v) => v;
export const useTransition = () => [false, (f) => f?.()];
export const startTransition = (f) => f?.();
export const useOptimistic = (v) => [v, nothing];
export const useActionState = (_, v) => [v, nothing, false];
export const useEffectEvent = (f) => f;
export const useSyncExternalStore = (_, get, server) => (server ?? get)();
export const use = (v) => (v?.stack ? useContext(v) : undefined);
export const forwardRef = (render) => ({ $$forward: render });
export const memo = (type) => type;
export const lazy = () => () => null;
export const cache = (f) => f;
export const createRef = () => ({ current: null });
export const Suspense = ({ children }) => children;
export const StrictMode = Suspense;
export const Profiler = Suspense;
export class Component { constructor(props) { this.props = props; this.state = {}; } setState() {} }
Component.prototype.isReactComponent = true;
export const PureComponent = Component;

const VOID = new Set(['area', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'source', 'track', 'wbr']);
const UNSAFE = new Set(['script', 'style', 'iframe', 'object', 'embed', 'link', 'meta', 'base', 'noscript', 'template']);
const RENAMED = { className: 'class', htmlFor: 'for', defaultValue: 'value', srcSet: null, tabIndex: null, autoFocus: null, suppressHydrationWarning: null, dangerouslySetInnerHTML: null, contentEditable: null };
const kebab = (k) => k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
const UNITLESS = /^(opacity|font-weight|line-height|z-index|order|flex|flex-grow|flex-shrink|scale|aspect-ratio|grid-row|grid-column|stroke-width|fill-opacity|stroke-opacity|zoom|column-count|--.*)$/;

const cssText = (style) => {
  const out = {};
  for (const [k, v] of Object.entries(style ?? {})) {
    if (v == null || v === false || v === '' || typeof v === 'object' || typeof v === 'function') continue;
    const name = k.startsWith('--') ? k : kebab(k.replace(/^(Webkit|Moz|ms)/, (p) => '-' + p.toLowerCase()));
    out[name] = typeof v === 'number' && v !== 0 && !UNITLESS.test(name) ? `${v}px` : String(v);
  }
  return out;
};

const attribute = (k, v, svg) => {
  if (k === 'children' || k === 'style' || k === 'ref' || k === 'key' || /^on/i.test(k) || v == null || typeof v === 'function' || typeof v === 'symbol' || typeof v === 'object') return null;
  let name = k in RENAMED ? RENAMED[k] : k;
  if (!name || !/^[A-Za-z_][\w:.-]*$/.test(name)) return null;
  if (typeof v === 'boolean') {
    if (/^(aria|data)-/.test(name)) return [name, String(v)];
    return v ? [name.toLowerCase(), ''] : null;
  }
  if (svg) { if (!/^(viewBox|preserveAspectRatio|gradient|pattern|marker|std|spread|text(Length)|x|clipPathUnits|mask)/.test(name)) name = kebab(name); }
  else name = name.toLowerCase();
  if (/^((xlink:)?href|src|(form)?action)$/.test(name) && /^(javascript|vbscript|data:text\/html)/i.test(String(v).replace(/[\x00-\x20]/g, ''))) return null;
  return [name, String(v)];
};

/// Renders `node` to `{ tag, attrs, style, children }` and strings. `hooks.component(el, inner)`
/// may take over an element whose type is a function; it answers undefined to decline.
export function render(node, hooks = {}, svg = false, depth = 0) {
  if (depth > 400) throw new Error('This component nests without end.');
  if (node == null || typeof node === 'boolean') return [];
  if (typeof node === 'string' || typeof node === 'number') return String(node) === '' ? [] : [String(node)];
  if (Array.isArray(node)) return node.flatMap((n) => render(n, hooks, svg, depth + 1));
  if (typeof node === 'function') return [];
  if (!isValidElement(node)) return typeof node[Symbol.iterator] === 'function' ? render([...node], hooks, svg, depth + 1) : [];
  const { type, props } = node;
  const inner = (n, inSvg = svg) => render(n, hooks, inSvg, depth + 1);
  if (type === Fragment) return inner(props.children);
  if (type?.$$provider) {
    type.$$provider.stack.push(props.value);
    try { return inner(props.children); } finally { type.$$provider.stack.pop(); }
  }
  if (type?.stack) { // A context used as its own provider.
    type.stack.push(props.value);
    try { return inner(props.children); } finally { type.stack.pop(); }
  }
  if (typeof type === 'string') {
    if (++drawn > MOST) throw new Error('It draws too many layers.');
    // HTML reads `SCRIPT` as `script`; SVG names keep their case.
    const low = type.toLowerCase(), inSvg = svg || low === 'svg', tag = inSvg && low !== 'svg' ? type : low;
    if (!/^[a-z][\w:.-]*$/.test(low)) return [];
    if (tag === 'style') hooks.style?.(props.dangerouslySetInnerHTML?.__html ?? (typeof props.children === 'string' ? props.children : ''));
    if (UNSAFE.has(low) || low === 'title') return [];
    const attrs = {};
    for (const [k, v] of Object.entries(props)) {
      const a = attribute(k, v, inSvg);
      if (a) attrs[a[0]] = a[1];
    }
    // Its own name, whatever id the kit gave it, since its control points here.
    if (props.$id) attrs.id = props.$id;
    if (tag === 'textarea' && typeof props.children === 'string') attrs.value = props.children;
    const children = VOID.has(tag) || tag === 'textarea' ? [] : inner(props.children, inSvg && tag !== 'foreignObject');
    if (tag === 'select') { // Shown as the browser draws it: the picked option's text.
      const text = (e) => (typeof e === 'string' ? e : (e.text ?? e.children.map(text).join('')));
      const options = (e) => (typeof e === 'string' || e.text !== undefined ? [] : e.tag === 'option' ? [e] : e.children.flatMap(options));
      const all = children.flatMap(options), at = props.value ?? props.defaultValue;
      const one = all.find((o) => at !== undefined && (o.attrs.value ?? text(o).trim()) === String(at)) ?? all[0];
      delete attrs.value; attrs.role = 'combobox';
      return [{ tag: 'div', svg: false, attrs, style: cssText(props.style), children: one ? [text(one)] : children }];
    }
    return [{ tag, svg: inSvg, attrs, style: cssText(props.style), children: join(children), ...(props.$floating ? { floating: props.$floating } : {}), ...(props.$present ? { present: true } : {}), ...(props.$id ? { panel: true } : {}), ...(props.$moves ? { moves: props.$moves } : {}) }];
  }
  const taken = hooks.component?.(node, inner);
  if (taken !== undefined) return taken;
  if (type?.$$forward) return inner(type.$$forward(props, props.ref ?? null));
  if (typeof type === 'function') {
    if (type.prototype?.isReactComponent) return inner(new type(props).render());
    return inner(type(props));
  }
  throw new Error('An imported component is missing.');
}

const join = (children) => {
  const out = [];
  for (const c of children) {
    if (typeof c === 'string' && typeof out[out.length - 1] === 'string') out[out.length - 1] += c;
    else out.push(c);
  }
  return out;
};

export const useFormStatus = () => ({ pending: false });
export const createPortal = (children) => children;
export const flushSync = (f) => f?.();
export const jsx = (type, props, key) => createElement(type, key === undefined ? props : { ...props, key });
export const jsxs = jsx;
