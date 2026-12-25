// Stand-ins for the packages kits import. Each draws the still frame its component would show:
// Radix and Base UI parts, icons, a calendar, simple charts. Anything unknown becomes a box.

import { clsx } from 'clsx';
import { cva as realCva } from 'class-variance-authority';
import { twMerge, extendTailwindMerge } from 'tailwind-merge';
import { tv as realTv, createTV } from 'tailwind-variants';
import * as React from './react.js';
import { animation, look, timing } from './motion.js';

const { createElement: h, Fragment, createContext, useContext, Children, isValidElement, cloneElement } = React;

/// `open`: whether overlays show what they hold. `variants`: every cva a file defines.
export const run = { open: false, variants: [], ids: 0 };
/// Names what a control opens. Play follows `aria-controls` to it.
const wire = () => `ui-${++run.ids}`;
const slug = (id, value) => `${id}-${String(value).replace(/[^\w-]+/g, '-')}`;

const cn = (...a) => twMerge(clsx(a));
const cva = (base, config) => { run.variants.push(config ?? {}); return realCva(base, config); };
const tv = (config, o) => { run.variants.push(config ?? {}); return realTv(config, o); };

const call = (f, ...a) => (typeof f === 'function' ? f(...a) : undefined);
const NOTHING = () => null;
const pascal = (s) => s.replace(/(^|[-_/])(\w)/g, (_, __, c) => c.toUpperCase());

// ---- Slots and merging -------------------------------------------------------------------

export const mergeProps = (...all) => all.reduce((a, b) => {
  const out = { ...a };
  for (const [k, v] of Object.entries(b ?? {})) {
    if (k === 'className') out[k] = [a[k], v].filter(Boolean).join(' ');
    else if (k === 'style') out[k] = { ...a[k], ...v };
    else if (v !== undefined) out[k] = v;
  }
  return out;
}, {});

const Slot = ({ children, ...props }) => {
  const kids = Children.toArray(children);
  const at = kids.findIndex((k) => isValidElement(k) && k.type !== Slottable);
  const slottable = kids.findIndex((k) => isValidElement(k) && k.type === Slottable);
  if (slottable >= 0) {
    const inner = Children.toArray(kids[slottable].props.children)[0];
    if (!isValidElement(inner)) return h(Fragment, null, children);
    const next = [...kids]; next[slottable] = h(Fragment, null, inner.props.children);
    return cloneElement(inner, mergeProps(props, inner.props), ...next);
  }
  if (at < 0) return kids.length ? h('span', props, children) : null;
  return cloneElement(kids[at], { ...mergeProps(props, kids[at].props) });
};
const Slottable = ({ children }) => children;

/// Draws `tag`, or what `asChild` or `render` puts in its place.
const draw = (tag, { asChild, render, state, children, className, style, nativeButton, keepMounted, ...props }, data = {}) => {
  const all = { ...data, ...props, className: call(className, state ?? data.$ ?? {}) ?? (typeof className === 'function' ? undefined : className), style: typeof style === 'function' ? call(style, {}) : style, children: typeof children === 'function' ? children(data.$ ?? {}) : children };
  delete all.$;
  if (all.className === undefined) delete all.className;
  if (asChild) return h(Slot, all);
  if (typeof render === 'function') return render(all, data.$ ?? {});
  if (isValidElement(render)) return cloneElement(render, mergeProps(all, { ...render.props, children: render.props.children ?? all.children }));
  return h(tag, all);
};

const useRender = ({ defaultTagName = 'div', render, props = {}, state = {} }) => {
  const data = {};
  for (const [k, v] of Object.entries(state)) if (v !== undefined && v !== null && v !== false && typeof v !== 'object') data[`data-${k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())}`] = v === true ? '' : String(v);
  return draw(defaultTagName, { ...props, render }, { ...data, $: state });
};

// ---- Radix, Base UI and their relatives ----------------------------------------------------

const MODAL = /^(Dialog|AlertDialog|Drawer|ContextMenu|Sheet|Modal)$/;
const OVERLAY = /^(Dialog|AlertDialog|Drawer|ContextMenu|Sheet|Modal|Popover|Tooltip|HoverCard|PreviewCard|DropdownMenu|Menu|Select|Combobox|Autocomplete|Toast)$/;
const TOGGLES = /^(Checkbox|Switch|Toggle|Radio)$/;
const GROUPS = /^(Tabs|Accordion|RadioGroup|ToggleGroup|Select|CheckboxGroup|Combobox)$/;

const Kind = createContext({ kind: null, open: false });
const Group = createContext(null);
const On = createContext(null);

const list = (v) => (Array.isArray(v) ? v : v == null || v === '' ? [] : [v]);
const flag = (on, name) => (on ? { [`data-${name}`]: '' } : {});
const text = (c) => Children.toArray(c).map((x) => (isValidElement(x) ? text(x.props.children) : String(x))).join('');
const seek = (children, value) => {
  for (const c of Children.toArray(children)) {
    if (!isValidElement(c)) continue;
    if (c.props.value === value && c.props.children) return text(c.props.children);
    const found = seek(typeof c.props.children === 'function' ? null : c.props.children, value);
    if (found) return found;
  }
  return null;
};
const firstValue = (children) => {
  for (const c of Children.toArray(children)) {
    if (!isValidElement(c)) continue;
    if (c.props.value !== undefined && typeof c.props.value !== 'object') return c.props.value;
    const found = typeof c.props.children === 'function' ? undefined : firstValue(c.props.children);
    if (found !== undefined) return found;
  }
  return undefined;
};

const TAGS = {
  Trigger: 'button', Close: 'button', Cancel: 'button', Action: 'button', Button: 'button', Toggle: 'button', Clear: 'button', Increment: 'button', Decrement: 'button',
  Title: 'h2', Heading: 'h2', Description: 'p', Header: 'h3', Link: 'a', Input: 'input', Label: 'label', Value: 'span', Icon: 'span', Indicator: 'span', ItemIndicator: 'span', ItemText: 'span', Thumb: 'span', Fallback: 'span', Text: 'span', Shortcut: 'span', Image: 'img', Img: 'img', Form: 'form', TextArea: 'textarea', Textarea: 'textarea', Table: 'table', Separator: 'div',
};
const DROP = ['asChild', 'defaultOpen', 'open', 'defaultValue', 'modal', 'delayDuration', 'delay', 'closeDelay', 'openDelay', 'skipDelayDuration', 'sideOffset', 'alignOffset', 'align', 'side', 'position', 'collapsible', 'collisionPadding', 'avoidCollisions', 'forceMount', 'textValue', 'shouldFilter', 'loop', 'decorative', 'defaultChecked', 'checked', 'indeterminate', 'pressed', 'defaultPressed', 'multiple', 'items', 'itemToStringValue', 'autoHighlight', 'positionMethod', 'anchor', 'alignItemWithTrigger', 'openOnHover', 'thumbAlignment', 'getValueLabel', 'locale', 'format', 'pressedKeys'];
const without = (props) => { const out = { ...props }; for (const k of DROP) if (k !== 'asChild') delete out[k]; return out; };

/// What an overlay holds. A closed one is drawn too, but hidden, so that Play can open it.
const popup = (own, rest, props) => draw('div', {
  ...rest, $id: own.id, hidden: !own.open, $floating: own.kind === 'Menubar' && !own.sub ? 'below' : true,
  ...(own.bare ? { style: { padding: 8, background: 'var(--popover)', color: 'var(--popover-foreground)', border: '1px solid var(--border)', borderRadius: 'var(--radius)', boxShadow: '0 4px 6px rgba(0, 0, 0, 0.1)', width: 'max-content', ...props.style } } : {}),
}, {
  role: /^(Tooltip|HoverCard|PreviewCard)$/.test(own.kind) ? 'tooltip' : /^(Select|Combobox|Autocomplete)$/.test(own.kind) ? 'listbox' : /Menu/.test(own.kind) ? 'menu' : /Dialog|Drawer|Popover|Sheet/.test(own.kind) ? 'dialog' : undefined,
  ...(/^(Dialog|AlertDialog|Drawer|Sheet|Modal)$/.test(own.kind) ? { 'aria-modal': 'true' } : {}),
  'data-state': 'open', 'data-open': '', 'data-side': props.side ?? (own.sub ? 'right' : own.kind === 'Tooltip' ? 'top' : 'bottom'), 'data-align': props.align ?? (/^(Popover|HoverCard|PreviewCard|Tooltip)$/.test(own.kind) ? 'center' : 'start'),
});

function part(kind, name) {
  const P = (props) => {
    const outer = useContext(Kind), group = useContext(Group), on = useContext(On);
    const { children, className } = props;
    const rest = without(props);
    const side = { 'data-side': props.side ?? 'bottom', 'data-align': props.align ?? 'center' };

    if (/^(Portal|Provider|Positioner|Arrow|Backdrop|Overlay|ScrollUpButton|ScrollDownButton|ScrollUpArrow|ScrollDownArrow|Handle|BubbleInput|HiddenInput)$/.test(name)) {
      if (/^(Portal|Provider|Positioner)$/.test(name)) return h(Fragment, null, children);
      return name === 'Handle' && className ? draw('div', rest) : null;
    }
    if (name === 'Root' || name === kind) {
      if (kind === 'Slot') return h(Slot, props);
      const open = props.open ?? props.defaultOpen ?? run.open;
      const wrap = (value, el) => h(Kind.Provider, { value: { kind, open, props, id: wire() } }, el);
      if (OVERLAY.test(kind)) {
        const value = props.value ?? props.defaultValue ?? (props.selectedKey ?? undefined);
        return wrap(null, h(Group.Provider, { value: { kind, value: list(value), all: children, props } }, typeof children === 'function' ? children({}) : children));
      }
      if (GROUPS.test(kind)) {
        let value = props.value ?? props.defaultValue;
        if (list(value).length === 0 && /^(Tabs|Accordion)$/.test(kind)) value = firstValue(children);
        const orientation = props.orientation ?? (kind === 'Accordion' ? 'vertical' : 'horizontal');
        const single = kind === 'Accordion' || kind === 'ToggleGroup' ? !(props.type === 'multiple' || props.multiple) : null;
        return h(Group.Provider, { value: { kind, value: list(value), all: children, disabled: props.disabled, id: wire() } }, draw('div', { ...rest, value: undefined, type: undefined, disabled: undefined }, { ...(single === null ? {} : { 'data-type': single ? 'single' : 'multiple' }), ...(kind === 'RadioGroup' ? { role: 'radiogroup' } : kind === 'ToggleGroup' ? { role: 'group' } : {}), 'data-orientation': orientation }));
      }
      if (TOGGLES.test(kind)) {
        const checked = !!(props.checked ?? props.defaultChecked ?? props.pressed ?? props.defaultPressed ?? props.selected ?? (kind === 'Radio' && group?.value.includes(props.value)));
        const mixed = props.checked === 'indeterminate' || props.indeterminate;
        const state = kind === 'Toggle' ? (checked ? 'on' : 'off') : mixed ? 'indeterminate' : checked ? 'checked' : 'unchecked';
        const data = { type: 'button', ...(kind === 'Toggle' ? { 'aria-pressed': checked } : { role: kind === 'Radio' ? 'radio' : kind.toLowerCase(), 'aria-checked': mixed ? 'mixed' : checked }), 'data-state': state, ...flag(checked, kind === 'Toggle' ? 'pressed' : 'checked'), ...flag(!checked && kind !== 'Toggle', 'unchecked'), ...flag(props.disabled, 'disabled') };
        return h(On.Provider, { value: { state, checked: checked || mixed } }, draw('button', { ...rest, value: undefined, name: undefined, required: undefined }, data));
      }
      if (kind === 'Collapsible') return h(On.Provider, { value: { open, id: wire() } }, draw('div', rest, { 'data-state': open ? 'open' : 'closed' }));
      if (kind === 'Slider') {
        const max = props.max ?? 100, min = props.min ?? 0, value = list(props.value ?? props.defaultValue ?? [50]);
        const at = value.map((v) => ((v - min) / (max - min)) * 100);
        return h(On.Provider, { value: { at, thumb: { n: 0 }, vertical: props.orientation === 'vertical' } }, draw('span', { ...without(rest), min: undefined, max: undefined, step: undefined, value: undefined, style: { position: 'relative', ...props.style } }, { 'data-orientation': props.orientation ?? 'horizontal' }));
      }
      if (/^(Progress|Meter)$/.test(kind)) return h(On.Provider, { value: { progress: props.value ?? 0 } }, draw('div', { ...rest, value: undefined, max: undefined }, { role: 'progressbar', 'aria-valuenow': props.value ?? 0 }));
      if (kind === 'Avatar') return h(On.Provider, { value: { fallback: true } }, draw('span', rest));
      if (kind === 'Separator') return draw('div', { ...rest, orientation: undefined }, { role: 'none', 'data-orientation': props.orientation ?? 'horizontal' });
      if (kind === 'Label') return draw('label', rest);
      if (kind === 'AspectRatio') return h('div', { style: { position: 'relative', width: '100%', aspectRatio: String(Math.round((props.ratio ?? 1) * 1e4) / 1e4) } }, draw('div', { ...rest, ratio: undefined, style: { position: 'absolute', inset: 0, ...props.style } }));
      if (kind === 'NavigationMenu') return h(Kind.Provider, { value: { kind, open: false } }, draw('nav', { ...rest, viewport: undefined }));
      if (kind === 'Button') return draw('button', rest, { type: 'button', ...flag(props.disabled, 'disabled') });
      if (kind === 'Input') return draw('input', { ...props, asChild: undefined });
      if (kind === 'VisuallyHidden') return null;
      if (kind === 'Form') return draw('form', rest);
      if (kind === 'ScrollArea') return draw('div', { ...rest, type: undefined, scrollHideDelay: undefined });
      return draw(/^Item$/.test(kind) ? 'div' : 'div', rest);
    }

    const own = outer.kind === kind || OVERLAY.test(kind) ? outer : { open: false };
    if (/^(Trigger|Anchor|SubTrigger)$/.test(name) && OVERLAY.test(kind) || (kind === 'Menubar' && /Trigger$/.test(name))) {
      if (own.open && MODAL.test(kind) && name === 'Trigger') return null;
      if (kind === 'ContextMenu' && name === 'Trigger' && run.open) return null;
      const sub = name === 'SubTrigger' || name === 'SubmenuTrigger';
      const empty = kind === 'Select' && !group?.value.length;
      const wired = own.id ? { 'aria-controls': own.id, 'aria-expanded': !!own.open && !sub, ...(/^(Select|Combobox|Autocomplete)$/.test(kind) ? { role: 'combobox' } : {}) } : {};
      return draw(sub ? 'div' : 'button', rest, { ...wired, ...(sub ? { role: 'menuitem' } : { type: 'button' }), 'data-state': own.open && !sub ? 'open' : 'closed', ...flag(own.open && !sub, 'popup-open'), ...flag(empty, 'placeholder') });
    }
    if (/^(Content|Popup)$/.test(name) && (OVERLAY.test(kind) || kind === 'Menubar' || kind === 'NavigationMenu')) {
      return popup(kind === 'NavigationMenu' ? { kind, id: on?.id, bare: true } : own, rest, props);
    }
    if (/^Sub(menu)?(Root)?$/.test(name)) return h(Kind.Provider, { value: { kind, open: false, sub: true, id: wire() } }, children);
    if (name === 'SubContent') return popup(own, rest, props);
    if (name === 'Viewport' && kind === 'NavigationMenu') return null;
    if (kind === 'NavigationMenu' && name === 'Item') return h(On.Provider, { value: { id: wire() } }, draw('div', { ...rest, value: undefined }));
    if (kind === 'Menubar' && name === 'Menu') return h(Kind.Provider, { value: { kind, id: wire(), open: run.open && !run.menu && (run.menu = true) } }, h('div', { style: { position: 'relative', display: 'flex' } }, children));
    if (name === 'Viewport' || name === 'List' && kind === 'Select') return kind === 'ScrollArea' ? draw('div', rest) : className ? draw('div', rest) : h(Fragment, null, children);
    if (kind === 'ScrollArea' || /^Scrollbar|Corner$/.test(name)) return name === 'Content' ? draw('div', rest) : null;

    if (name === 'Value') {
      if (/^(Progress|Meter|Slider)$/.test(kind)) return draw('span', { ...rest, children: typeof children === 'function' ? children(`${on?.progress ?? 0}%`, on?.progress) : children ?? `${on?.progress ?? on?.at?.[0] ?? 0}%` });
      const value = group?.value[0];
      const shown = typeof children === 'function' ? children(value ?? null) : children ?? (value !== undefined ? seek(group.all, value) ?? String(value?.label ?? value) : props.placeholder);
      return draw('span', { ...rest, placeholder: undefined, children: shown }, flag(value === undefined, 'placeholder'));
    }
    if (kind === 'Avatar') {
      if (name === 'Image') return null;
      return draw('span', rest);
    }
    if (kind === 'Slider') {
      if (name === 'Range' || name === 'Indicator') { const a = on.at.length > 1 ? Math.min(...on.at) : 0, b = Math.max(...on.at); return draw('span', { ...rest, style: { position: 'absolute', ...(on.vertical ? { bottom: `${a}%`, height: `${b - a}%` } : { left: `${a}%`, width: `${b - a}%` }), ...props.style } }, { 'data-orientation': on.vertical ? 'vertical' : 'horizontal' }); }
      if (name === 'Thumb') { const at = on.at[on.thumb.n++ % on.at.length]; return h('span', { style: { position: 'absolute', ...(on.vertical ? { bottom: `${at}%`, transform: 'translateY(50%)' } : { left: `${at}%`, transform: 'translateX(-50%)' }) } }, draw('span', { ...rest, index: undefined }, { role: 'slider' })); }
      return draw('span', rest, { 'data-orientation': on?.vertical ? 'vertical' : 'horizontal' });
    }
    if (/^(Progress|Meter)$/.test(kind)) return draw('div', name === 'Indicator' && !props.style ? { ...rest, style: { width: `${on?.progress ?? 0}%`, height: '100%' } } : rest);

    if (/Indicator$/.test(name) && kind !== 'Tabs' && kind !== 'NavigationMenu') {
      const shown = on?.checked ?? false;
      return draw('span', { ...rest, ...(props.keepMounted ? {} : { $present: true }) }, { 'data-state': on?.state ?? 'checked', ...flag(shown, 'checked') });
    }
    if (name === 'Thumb') return draw('span', rest, { 'data-state': on?.state, ...flag(on?.checked, 'checked'), ...flag(!on?.checked, 'unchecked') });

    const chosen = props.value !== undefined && (group?.value.includes(props.value) || on?.value === props.value);
    if (/^(CheckboxItem|RadioItem)$/.test(name)) {
      const checked = !!(props.checked ?? props.defaultChecked ?? chosen);
      return h(On.Provider, { value: { state: checked ? 'checked' : 'unchecked', checked } }, draw('div', { ...rest, value: undefined }, { role: name === 'RadioItem' ? 'menuitemradio' : 'menuitemcheckbox', 'aria-checked': checked, 'data-state': checked ? 'checked' : 'unchecked', ...flag(checked, 'checked'), ...flag(props.disabled, 'disabled') }));
    }
    if (name === 'RadioGroup') return h(Group.Provider, { value: { kind, value: list(props.value ?? props.defaultValue) } }, draw('div', { ...rest, value: undefined }, { role: 'group' }));
    if (/^(Item|Tab|Radio)$/.test(name) || (name === 'Trigger' && kind === 'Tabs')) {
      if (kind === 'Accordion') return h(On.Provider, { value: { open: chosen, value: props.value, id: slug(group?.id, props.value) } }, draw('div', { ...rest, value: undefined }, { 'data-state': chosen ? 'open' : 'closed', ...flag(chosen, 'open'), 'data-orientation': 'vertical' }));
      if (kind === 'RadioGroup' || name === 'Radio') return h(On.Provider, { value: { state: chosen ? 'checked' : 'unchecked', checked: chosen } }, draw('button', { ...rest, value: undefined }, { type: 'button', role: 'radio', 'aria-checked': chosen, 'data-state': chosen ? 'checked' : 'unchecked', ...flag(chosen, 'checked') }));
      if (kind === 'ToggleGroup') return draw('button', { ...rest, value: undefined }, { type: 'button', 'aria-pressed': chosen, 'data-state': chosen ? 'on' : 'off', ...flag(chosen, 'pressed') });
      if (kind === 'Tabs') return draw('button', { ...rest, value: undefined }, { type: 'button', role: 'tab', 'aria-controls': slug(group?.id, props.value), 'aria-selected': chosen, 'data-state': chosen ? 'active' : 'inactive', ...flag(chosen, 'active'), ...flag(chosen, 'selected'), 'data-orientation': 'horizontal' });
      const item = /^(Select|Combobox|Autocomplete)$/.test(kind);
      return h(On.Provider, { value: { state: chosen ? 'checked' : 'unchecked', checked: chosen } }, draw('div', { ...rest, value: undefined }, item ? { role: 'option', 'aria-selected': chosen, 'data-state': chosen ? 'checked' : 'unchecked', ...flag(chosen, 'selected') } : kind === 'NavigationMenu' ? {} : { role: 'menuitem', ...flag(props.disabled, 'disabled') }));
    }
    if (kind === 'Accordion' || kind === 'Collapsible') {
      const open = on?.open ?? false;
      const data = { 'data-state': open ? 'open' : 'closed', ...flag(open, 'open'), ...flag(open, 'panel-open') };
      if (/^(Content|Panel)$/.test(name)) return draw('div', { ...rest, $id: on?.id, hidden: !open }, { 'data-state': 'open', 'data-open': '' });
      return draw(name === 'Trigger' || name === 'CollapsibleTrigger' ? 'button' : name === 'Header' ? 'h3' : 'div', rest, name === 'Trigger' ? { type: 'button', 'aria-controls': on?.id, 'aria-expanded': open, ...data } : data);
    }
    if (kind === 'Tabs') {
      if (/^(Content|Panel)$/.test(name)) return draw('div', { ...rest, value: undefined, $id: slug(group?.id, props.value), hidden: !chosen }, { role: 'tabpanel', 'data-state': 'active' });
      if (name === 'Indicator') return null;
      return draw('div', { ...rest, activateOnFocus: undefined }, name === 'List' ? { role: 'tablist', 'data-orientation': 'horizontal' } : {});
    }
    if (kind === 'NumberField' && name === 'Input') return draw('input', rest, { value: '1' });
    if (/^(Group|OptGroup)$/.test(name) && !className) return draw('div', rest, { role: 'group' });
    if (/Separator$/.test(name)) return draw('div', rest, { role: 'separator' });
    if (/^(Empty|Status|Error|Validity|Icon)$/.test(name) && (name !== 'Icon')) return name === 'Error' ? draw('p', { ...rest, match: undefined }) : null;
    if (name === 'Link') return draw('a', { ...rest, active: undefined }, flag(props.active, 'active'));
    if (/Trigger$|^(Close|Cancel|Action|Clear|Increment|Decrement)$/.test(name)) return draw('button', rest, { type: 'button', ...(kind === 'NavigationMenu' ? { 'data-state': 'closed', 'aria-controls': on?.id, 'aria-expanded': false } : own.id && /^(Close|Cancel|Action)$/.test(name) ? { 'aria-controls': own.id } : {}) });
    return draw(TAGS[name] ?? (/Label$/.test(name) ? 'div' : 'div'), rest);
  };
  P.displayName = `${kind}.${name}`;
  P.$$part = true;
  return P;
}

const memoParts = new Map();
const parts = (kind) => {
  if (!memoParts.has(kind)) {
    const made = {};
    memoParts.set(kind, new Proxy(part(kind, 'Root'), {
      get: (t, k) => (typeof k === 'symbol' || /^(prototype|displayName|\$\$|length|name|defaultProps|stack)/.test(k) ? t[k] : k === 'default' ? undefined : (made[k] ??= part(kind, k.startsWith(kind) && k !== kind ? k.slice(kind.length) || 'Root' : k))),
    }));
  }
  return memoParts.get(kind);
};
/// Both `import { Dialog }` with parts on it and `import * as Dialog` with parts beside it.
const family = (kind) => proxy((k) => (k === kind ? parts(kind) : parts(kind)[k]));

const proxy = (get, own = {}) => new Proxy(own, {
  get: (t, k) => (k in t ? t[k] : typeof k === 'symbol' || k === '__esModule' || k === 'then' || k === '$$typeof' ? (k === '__esModule' ? true : undefined) : k === 'default' ? (t.default = get('default')) : (t[k] = get(k))),
  has: () => true,
});

// ---- Icons ---------------------------------------------------------------------------------

const icons = new Map();
const icon = (library, name) => {
  const id = `${library}/${name}`;
  if (!icons.has(id)) {
    const I = ({ size = 24, strokeWidth = 2, className, color, absoluteStrokeWidth, stroke, icon: _, ...props }) => {
      const found = globalThis.__icon?.(library, name) ?? { name: 'circle', nodes: [['circle', { cx: 12, cy: 12, r: 9 }]] };
      return h('svg', { xmlns: 'http://www.w3.org/2000/svg', width: size, height: size, viewBox: found.viewBox ?? '0 0 24 24', fill: 'none', stroke: color ?? 'currentColor', strokeWidth, strokeLinecap: 'round', strokeLinejoin: 'round', 'aria-label': found.name, ...props, className }, ...found.nodes.map(([tag, a]) => h(tag, a)));
    };
    I.$$icon = true;
    icons.set(id, I);
  }
  return icons.get(id);
};
const iconName = (n) => (/^(Bold|Outline)(Icon)?$/.test(n) ? n.replace(/Icon$/, '') : n.replace(/^(Lucide|Icon|Ri|Hi|Fa|Md|Si|Tb|Bs)(?=[A-Z])/, '').replace(/(Icon|Line|Fill|Filled|Outline|Regular|Bold)$/, '')).replace(/([a-z\d])([A-Z])/g, '$1-$2').replace(/([A-Z]+)([A-Z][a-z])/g, '$1-$2').replace(/([a-z])(\d)/g, '$1-$2').toLowerCase();
const iconSet = (library) => proxy((k) => (k === 'default' ? {} : /^[A-Z]/.test(k) ? icon(library, iconName(k)) : k === 'icons' ? {} : NOTHING));

// ---- Motion --------------------------------------------------------------------------------

const MOTION = ['initial', 'animate', 'exit', 'transition', 'variants', 'whileHover', 'whileTap', 'whileInView', 'whileFocus', 'whileDrag', 'viewport', 'layout', 'layoutId', 'drag', 'dragConstraints', 'dragElastic', 'dragMomentum', 'dragListener', 'dragControls', 'custom', 'inherit', 'layoutScroll', 'transformTemplate'];
const value = (v) => ({ get: () => v, set() {}, on: () => () => {}, onChange: () => () => {}, getVelocity: () => 0, jump() {}, stop() {}, toString: () => String(v) });
const Moving = createContext(null);
const moving = (tag) => {
  const M = (props) => {
    const around = useContext(Moving);
    const out = { ...props };
    for (const k of MOTION) delete out[k];
    if (out.style) out.style = Object.fromEntries(Object.entries(out.style).map(([k, v]) => [k, v?.get ? v.get() : v]).filter(([k]) => !/^(x|y|scale|rotate|rotateX|rotateY|scaleX|scaleY)$/.test(k)));
    if (out.children?.get) out.children = out.children.get();
    // A name stands for a look in `variants`, and goes for the layers inside too.
    const { variants = {}, custom } = props;
    const named = (v) => { const one = Array.isArray(v) ? v[v.length - 1] : v, x = typeof one === 'string' ? variants[one] : one; return typeof x === 'function' ? x(custom, {}, {}) : x; };
    const shown = ['visible', 'show', 'animate', 'open', 'enter'].find((k) => k in variants);
    const to = props.animate?.start ? shown : props.whileInView ?? props.animate ?? around?.to, from = props.initial === undefined ? around?.from : props.initial;
    const [start, end] = [named(from), named(to)];
    const t = { ...props.transition, ...end?.transition };
    let late = 0;
    if (around && props.animate === undefined && props.whileInView === undefined && Object.keys(variants).length) late = around.late + around.step * around.n++;
    const moved = end && typeof end === 'object' ? animation(start, end, t, late) : null;
    const [hover, tap] = [props.whileHover, props.whileTap].map((v) => { const x = named(v); const l = x && typeof x === 'object' ? look(x) : {}; return Object.keys(l).length ? l : undefined; });
    if (moved) out.style = { ...out.style, animation: moved };
    if (hover || tap) {
      const { duration, ease } = timing(props.transition, true);
      out.style = { ...out.style, transitionProperty: 'all', transitionDuration: `${Math.round(duration * 1000)}ms`, transitionTimingFunction: ease };
      out.$moves = { hover, tap };
    }
    const label = (v) => typeof v === 'string' || Array.isArray(v);
    const number = (v) => (typeof v === 'number' ? v : 0);
    return h(Moving.Provider, { value: label(to) ? { from: label(from) ? from : undefined, to, late: late + number(t.delayChildren), step: number(t.staggerChildren), n: 0 } : null }, h(tag, out));
  };
  return M;
};
const motionTags = {};
const motion = new Proxy((c) => moving(c), { get: (_, k) => (k === 'create' ? moving : typeof k === 'symbol' ? undefined : (motionTags[k] ??= moving(k))) });
const motionPackage = proxy((k) => {
  if (k === 'motion' || k === 'm' || k === 'default') return motion;
  if (/^(AnimatePresence|LazyMotion|MotionConfig|LayoutGroup)$/.test(k)) return ({ children }) => children;
  if (k === 'useInView') return () => true;
  if (k === 'useReducedMotion') return () => false;
  if (k === 'useMotionValue' || k === 'useSpring' || k === 'useVelocity') return (v) => value(v?.get ? v.get() : v ?? 0);
  if (k === 'useTransform') return (v, a, b) => value(typeof v === 'function' ? v() : typeof a === 'function' ? a(Array.isArray(v) ? v.map((x) => x.get()) : v?.get?.() ?? 0) : b?.[0] ?? 0);
  if (k === 'useMotionTemplate') return (s, ...v) => value(s.reduce((a, x, i) => a + x + (v[i] !== undefined ? v[i].get?.() ?? v[i] : ''), ''));
  if (k === 'useAnimate') return () => [{ current: null }, () => Promise.resolve()];
  if (/^(useAnimation|useAnimationControls|useDragControls)$/.test(k)) return () => ({ start() {}, stop() {}, set() {} });
  if (k === 'useScroll') return () => ({ scrollY: value(0), scrollYProgress: value(0), scrollX: value(0), scrollXProgress: value(0) });
  if (k === 'motionValue') return value;
  return /^[A-Z]/.test(k) ? ({ children }) => children : () => undefined;
});

// ---- Command menu, calendar, charts and other single packages --------------------------------

const cmdk = (name) => ({ children, className, heading, value: _, shouldFilter, filter, loop, keywords, forceMount, onSelect, onValueChange, disabled, label, open, onOpenChange, container, ...props }) => {
  const base = { className, ...props };
  const key = { [`cmdk-${name}`]: '' };
  if (name === 'input') return h('input', { ...key, type: 'text', role: 'combobox', ...base });
  if (name === 'empty' || name === 'loading') return null;
  if (name === 'group') return h('div', { ...key, role: 'presentation', ...base }, heading && h('div', { 'cmdk-group-heading': '' }, heading), h('div', { 'cmdk-group-items': '', role: 'group' }, children));
  if (name === 'list') return h('div', { ...key, role: 'listbox', ...base }, h('div', { 'cmdk-list-sizer': '' }, children));
  if (name === 'item') {
    // Kits mark the picked item with an icon they fade in themselves.
    const kids = Children.toArray(children), faded = (c) => (isValidElement(c) && typeof c.props.className === 'string' ? /(^|\s)opacity-(0|100)(?=\s|$)/.exec(c.props.className)?.[2] : undefined);
    const picked = kids.some((c) => faded(c) === '100');
    const drawn = kids.map((c) => (faded(c) ? cloneElement(c, { className: `${c.props.className} [[data-state=checked]_&]:opacity-100 [[data-state=unchecked]_&]:opacity-0` }) : c));
    return h('div', { ...key, role: 'option', 'data-disabled': String(!!disabled), 'data-selected': 'false', 'aria-selected': 'false', ...(kids.some(faded) ? { 'data-state': picked ? 'checked' : 'unchecked' } : {}), ...base }, drawn);
  }
  if (name === 'dialog') return run.open ? h('div', { ...key, $floating: true, ...base }, children) : null;
  return h('div', { ...key, ...base }, children);
};
const Command = Object.assign(cmdk('root'), Object.fromEntries(['Input', 'List', 'Item', 'Group', 'Separator', 'Empty', 'Loading', 'Dialog'].map((n) => [n, cmdk(n.toLowerCase())])));

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const same = (a, b) => a instanceof Date && b instanceof Date && a.toDateString() === b.toDateString();
/// Kits show a fixed month, so the same component always draws the same layers.
export const TODAY = new Date(2026, 0, 14);

/// Whether `day` is one that react-day-picker's `disabled` names.
const picks = (matcher, day) => {
  const at = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(), date = at(day);
  const one = (m) => {
    if (typeof m === 'boolean') return m;
    if (typeof m === 'function') return !!m(day);
    if (m instanceof Date) return at(m) === date;
    if (!m || typeof m !== 'object') return false;
    if ('dayOfWeek' in m) return list(m.dayOfWeek).includes(day.getDay());
    if ('from' in m) { const [a, b] = [m.from, m.to ?? m.from].map((d) => (d ? at(d) : NaN)).sort((x, y) => x - y); return date >= a && date <= b; }
    const before = m.before ? date < at(m.before) : null, after = m.after ? date > at(m.after) : null;
    if (before !== null && after !== null) return at(m.before) > at(m.after) ? before && after : before || after;
    return before ?? after ?? false;
  };
  return (Array.isArray(matcher) ? matcher : [matcher]).some(one);
};

const CELL = { width: 'var(--cell-size, 2.25rem)', height: 'var(--cell-size, 2.25rem)', flex: 'none' };
function DayPicker({ className, classNames = {}, components = {}, selected, mode, numberOfMonths = 1, showOutsideDays = true, captionLayout = 'label', formatters = {}, defaultMonth, month, disabled, style, showWeekNumber, ...rest }) {
  const c = (k) => (typeof classNames[k] === 'string' ? classNames[k] : undefined);
  const start = month ?? defaultMonth ?? (selected instanceof Date ? selected : selected?.from) ?? TODAY;
  const Chevron = components.Chevron ?? (({ orientation, className: k }) => h(icon('lucide', `chevron-${orientation}`), { className: k, size: 16 }));
  const DayButton = components.DayButton ?? 'button', Root = components.Root;
  const nav = (dir) => h('button', { type: 'button', className: c(dir === 'left' ? 'button_previous' : 'button_next') ?? c(`nav_button`) }, h(Chevron, { orientation: dir, className: c('chevron') }));
  const data = {};
  for (const [k, v] of Object.entries(rest)) if (/^data-/.test(k)) data[k] = v;
  const grid = (n) => {
    const at = new Date(start.getFullYear(), start.getMonth() + n, 1), day0 = 1 - at.getDay();
    const count = Math.ceil((at.getDay() + new Date(at.getFullYear(), at.getMonth() + 1, 0).getDate()) / 7);
    const day = (d) => {
      const outside = d.getMonth() !== at.getMonth();
      const range = selected?.from && selected?.to && !outside;
      const picked = !outside && (same(d, selected) || (Array.isArray(selected) && selected.some((s) => same(s, d))) || (range && d >= selected.from && d <= selected.to));
      const modifiers = { outside, today: !outside && same(d, TODAY), selected: picked, range_start: !!range && same(d, selected.from), range_end: !!range && same(d, selected.to), range_middle: !!range && d > selected.from && d < selected.to, focused: false, disabled: picks(disabled, d) };
      const cls = [c('day') ?? c('cell'), ...Object.entries(modifiers).filter(([, v]) => v).map(([k]) => c(k))].filter(Boolean).join(' ');
      const shown = outside && !showOutsideDays ? null : h(DayButton, typeof DayButton === 'string' ? { type: 'button', className: c('day_button'), disabled: modifiers.disabled } : { type: 'button', className: c('day_button'), disabled: modifiers.disabled, day: { date: d, displayMonth: at, outside }, modifiers }, String(d.getDate()));
      return h('td', { className: cls, role: 'gridcell', style: CELL, 'data-selected': picked || undefined, 'data-outside': outside || undefined, 'data-today': modifiers.today || undefined, 'data-disabled': modifiers.disabled || undefined }, shown);
    };
    return h('div', { className: c('month') },
      h('div', { className: c('month_caption') ?? c('caption') }, h('span', { className: c('caption_label') }, `${MONTHS[at.getMonth()]} ${at.getFullYear()}`)),
      h('table', { className: c('month_grid') ?? c('table'), role: 'grid' },
        h('thead', null, h('tr', { className: c('weekdays') ?? c('head_row') }, ...['Su', 'Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa'].map((w) => h('th', { className: c('weekday') ?? c('head_cell'), style: { ...CELL, height: undefined } }, w)))),
        h('tbody', { className: c('weeks') }, ...Array.from({ length: count }, (_, w) => h('tr', { className: c('week') ?? c('row') }, ...Array.from({ length: 7 }, (_, i) => day(new Date(at.getFullYear(), at.getMonth(), day0 + w * 7 + i))))))));
  };
  const body = h('div', { className: c('months') }, h('nav', { className: c('nav') }, nav('left'), nav('right')), ...Array.from({ length: numberOfMonths }, (_, n) => grid(n)));
  const props = { className: [c('root'), className].filter(Boolean).join(' '), style, 'data-mode': mode, ...data };
  return Root ? h(Root, props, body) : h('div', props, body);
}

const W = 480, H = 270;
const Chart = (kind) => ({ data = [], children, layout }) => {
  const kids = []; const gather = (c) => Children.toArray(c).forEach((x) => { if (isValidElement(x)) { if (x.type === Fragment) gather(x.props.children); else kids.push(x); } }); gather(children);
  const of = (n) => kids.filter((k) => k.type?.$$chart === n);
  const series = [...of('Bar'), ...of('Line'), ...of('Area')];
  const key = of('XAxis')[0]?.props.dataKey;
  const base = H - (key ? 28 : 4);
  const max = Math.max(1, ...data.flatMap((d) => series.map((s) => +d[s.props.dataKey] || 0))) * 1.05;
  const x = (i) => ((i + 0.5) * W) / data.length, y = (v) => base - ((+v || 0) / max) * (base - 6);
  const out = [];
  if (of('CartesianGrid').length) for (let i = 0; i <= 4; i++) out.push(h('line', { x1: 0, x2: W, y1: 6 + ((base - 6) * i) / 4, y2: 6 + ((base - 6) * i) / 4, stroke: 'var(--border)', strokeOpacity: 0.6 }));
  const bars = of('Bar'), slot = (W / Math.max(data.length, 1)) * 0.8, bw = Math.max(1, (slot - 4 * (bars.length - 1)) / Math.max(bars.length, 1));
  bars.forEach((b, j) => data.forEach((d, i) => { const r = Math.min(+(Array.isArray(b.props.radius) ? b.props.radius[0] : b.props.radius) || 0, bw / 2); const v = y(d[b.props.dataKey]); out.push(h('rect', { x: x(i) - slot / 2 + j * (bw + 4), y: v, width: bw, height: base - v, rx: r, fill: d.fill ?? b.props.fill ?? 'var(--primary)' })); }));
  for (const s of [...of('Area'), ...of('Line')]) {
    const pts = data.map((d, i) => [data.length > 1 ? (i * W) / (data.length - 1) : W / 2, y(d[s.props.dataKey])]);
    const d = pts.map((p, i) => (i ? `C${(pts[i - 1][0] + p[0]) / 2} ${pts[i - 1][1]} ${(pts[i - 1][0] + p[0]) / 2} ${p[1]} ${p[0]} ${p[1]}` : `M${p[0]} ${p[1]}`)).join('');
    if (s.type.$$chart === 'Area') out.push(h('path', { d: `${d}L${W} ${base}L0 ${base}Z`, fill: String(s.props.fill ?? '').startsWith('url') ? s.props.stroke : s.props.fill, fillOpacity: s.props.fillOpacity ?? 0.4, stroke: 'none' }));
    out.push(h('path', { d, fill: 'none', stroke: s.props.stroke ?? 'var(--primary)', strokeWidth: s.props.strokeWidth ?? 2 }));
  }
  const pie = of('Pie')[0];
  if (pie) {
    const rows = pie.props.data ?? [], total = rows.reduce((a, r) => a + (+r[pie.props.dataKey] || 0), 0) || 1; let a0 = -Math.PI / 2;
    const at = (a, r) => `${W / 2 + r * Math.cos(a)} ${H / 2 + r * Math.sin(a)}`, inner = +pie.props.innerRadius || 0;
    rows.forEach((r) => { const a1 = a0 + ((+r[pie.props.dataKey] || 0) / total) * Math.PI * 2, big = a1 - a0 > Math.PI ? 1 : 0; out.push(h('path', { d: `M${at(a0, inner)}L${at(a0, 110)}A110 110 0 ${big} 1 ${at(a1, 110)}L${at(a1, inner)}${inner ? `A${inner} ${inner} 0 ${big} 0 ${at(a0, inner)}` : ''}Z`, fill: r.fill ?? 'var(--primary)' })); a0 = a1; });
  }
  const axis = of('XAxis')[0]?.props;
  const labels = key ? h('div', { style: { display: 'flex', width: '100%' } }, ...data.filter((_, i) => i % Math.ceil(data.length / 8) === 0).map((d) => h('span', { style: { flex: 1, textAlign: 'center', fontSize: 12, color: 'var(--muted-foreground)' } }, String(call(axis.tickFormatter, d[key]) ?? d[key])))) : null;
  return h('div', { style: { display: 'flex', flexDirection: 'column', width: '100%', height: '100%', gap: 8 } }, h('svg', { viewBox: `0 0 ${W} ${base + 2}`, preserveAspectRatio: 'none', style: { width: '100%', height: '100%', minHeight: 0, flex: '1 1 0px' } }, ...out), labels);
};
const recharts = proxy((k) => {
  if (k === 'ResponsiveContainer') return ({ children }) => children;
  if (/Chart$/.test(k)) return Chart(k);
  return Object.assign(NOTHING.bind(null), { $$chart: k });
});

const OTP = createContext({ slots: [] });
const otp = {
  OTPInputContext: OTP,
  OTPInput: ({ children, maxLength = 6, containerClassName, value: v = '', render, className }) => {
    const slots = Array.from({ length: maxLength }, (_, i) => ({ char: String(v || '')[i] ?? null, isActive: false, hasFakeCaret: false }));
    return h(OTP.Provider, { value: { slots } }, h('div', { className: containerClassName, 'data-input-otp-container': '' }, render ? render({ slots }) : children));
  },
};

const field = (name) => ({ name, value: '', onChange() {}, onBlur() {}, ref() {} });
const still = { error: undefined, invalid: false, isDirty: false, isTouched: false, errors: [] };
const FormContext = createContext({});
const form = () => ({ control: {}, register: field, handleSubmit: () => undefined, watch: () => undefined, getValues: () => ({}), setValue() {}, reset() {}, trigger() {}, getFieldState: () => still, formState: { errors: {}, isSubmitting: false, isValid: true } });
const hookForm = proxy((k) => ({
  useForm: form, useFormContext: form, useFormState: () => ({ errors: {} }), useWatch: () => undefined, useFieldArray: () => ({ fields: [], append() {}, remove() {} }),
  FormProvider: ({ children }) => children, Controller: ({ render, name, defaultValue }) => render({ field: { ...field(name), value: defaultValue ?? '' }, fieldState: still, formState: { errors: {} } }), default: {},
}[k] ?? (/^use/.test(k) ? form : ({ children }) => children)));

const format = (d, f = 'PPP') => { const x = new Date(d ?? TODAY); const M = MONTHS[x.getMonth()]; const p = (n) => String(n).padStart(2, '0'); return f === 'PPP' ? `${M} ${x.getDate()}, ${x.getFullYear()}` : f.replace(/LLLL|MMMM|LLL|MMM|yyyy|MM|dd|HH|hh|mm|d|y|a/g, (t) => ({ LLLL: M, MMMM: M, LLL: M.slice(0, 3), MMM: M.slice(0, 3), yyyy: x.getFullYear(), y: x.getFullYear(), MM: p(x.getMonth() + 1), dd: p(x.getDate()), d: x.getDate(), HH: p(x.getHours()), hh: p(x.getHours() % 12 || 12), mm: p(x.getMinutes()), a: x.getHours() < 12 ? 'AM' : 'PM' }[t])); };
const dates = proxy((k) => (k === 'format' ? format : /^(add|sub)Days$/.test(k) ? (d, n) => new Date(new Date(d).getTime() + (k[0] === 'a' ? n : -n) * 864e5) : /^is/.test(k) ? () => false : /^(formatDistance|formatRelative)/.test(k) ? () => '2 hours ago' : /^difference/.test(k) ? () => 1 : (d) => d));

const Img = ({ src, alt = '', width, height, fill, priority, quality, placeholder, blurDataURL, unoptimized, loader, sizes, ...p }) => h('img', { ...p, src: typeof src === 'object' ? src?.src : src, alt, width, height });
const Panel = ({ defaultSize, minSize, maxSize, collapsible, collapsedSize, order, id, children, style, ...p }) => h('div', { ...p, style: { flexGrow: parseFloat(defaultSize ?? 1), flexShrink: 1, flexBasis: '0px', overflow: 'hidden', ...style } }, children);
const PanelGroup = ({ direction, orientation, autoSaveId, children, style, ...p }) => { const d = direction ?? orientation ?? 'horizontal'; return h('div', { ...p, 'data-panel-group-direction': d, 'aria-orientation': d, style: { display: 'flex', flexDirection: d === 'vertical' ? 'column' : 'row', width: '100%', height: '100%', ...style } }, children); };
const PanelHandle = ({ children, withHandle, ...p }) => h('div', { role: 'separator', 'aria-orientation': 'vertical', 'data-panel-group-direction': 'horizontal', ...p }, children);

const sonner = {
  toast: proxy(() => () => {}, { default: () => {} }),
  Toaster: ({ className, style, icons: _ }) => h('div', { className, style: { ...style, display: 'flex', alignItems: 'center', gap: 12, width: 356, padding: 16, boxSizing: 'border-box', background: 'var(--popover)', color: 'var(--popover-foreground)', border: '1px solid var(--border)', borderRadius: 'var(--radius)', boxShadow: '0 4px 12px rgba(0, 0, 0, 0.1)', fontSize: 13 } },
    h('div', { style: { display: 'flex', flexDirection: 'column', gap: 2, flex: 1 } }, h('div', { style: { fontWeight: 500 } }, 'Event has been created'), h('div', { style: { color: 'var(--muted-foreground)' } }, 'Sunday, December 03, 2023 at 9:00 AM')),
    h('button', { style: { background: 'var(--primary)', color: 'var(--primary-foreground)', borderRadius: 4, fontSize: 12, fontWeight: 500, height: 24, padding: '0 8px' } }, 'Undo')),
};

const generic = (id) => proxy((k) => {
  if (k === 'default') return generic(id);
  if (/^use[A-Z]/.test(k)) return () => proxy((n) => (/^(is|has|can)/.test(n) ? false : () => undefined));
  if (/^[A-Z][A-Z\d_]+$/.test(k)) return k;
  if (/^[A-Z]/.test(k)) return parts(pascal(id.split('/').pop()).replace(/[^A-Za-z]/g, ''))[k];
  return () => undefined;
});

const RADIX = /^(Accordion|AlertDialog|AspectRatio|Avatar|Checkbox|Collapsible|ContextMenu|Dialog|DropdownMenu|Form|HoverCard|Label|Menubar|NavigationMenu|Popover|Progress|RadioGroup|ScrollArea|Select|Separator|Slider|Switch|Tabs|Toast|Toggle|ToggleGroup|Toolbar|Tooltip|VisuallyHidden|Combobox|Autocomplete|Field|Fieldset|Menu|Meter|NumberField|PreviewCard|Input|Button|Radio|CheckboxGroup)$/;
const reactPackage = proxy((k) => React[k] ?? (/^[A-Z]/.test(k) ? ({ children }) => children : () => undefined), { ...React });
reactPackage.default = reactPackage;

const fixed = {
  react: reactPackage, 'react-dom': reactPackage, 'react/jsx-runtime': reactPackage, 'react/jsx-dev-runtime': reactPackage,
  clsx: Object.assign((...a) => clsx(a), { clsx, default: clsx }), classnames: { default: clsx },
  cn: { cn, default: cn, clsx, twMerge, cva },
  'tailwind-merge': { twMerge, twJoin: clsx, extendTailwindMerge }, 'class-variance-authority': { cva, cx: clsx }, 'tailwind-variants': { tv, createTV, default: tv },
  'radix-ui': proxy((k) => (k === 'Slot' ? { Root: Slot, Slot, Slottable } : k === 'Direction' ? proxy(() => (/x/, ({ children }) => children)) : parts(k))),
  '@radix-ui/react-slot': { Slot, Root: Slot, Slottable, createSlot: () => Slot }, '@radix-ui/react-direction': { DirectionProvider: ({ children }) => children, useDirection: () => 'ltr' },
  '@radix-ui/react-use-controllable-state': { useControllableState: ({ prop, defaultProp }) => [prop ?? defaultProp, () => {}] },
  cmdk: { Command, CommandRoot: Command, useCommandState: (f) => f({ search: '', value: '', filtered: { count: 1 } }), defaultFilter: () => 1 },
  vaul: { Drawer: parts('Drawer') }, sonner, recharts, 'input-otp': otp, 'react-hook-form': hookForm,
  'react-day-picker': { DayPicker, getDefaultClassNames: () => ({}), useDayPicker: () => ({}), useNavigation: () => ({}), DayFlag: {}, SelectionState: {}, UI: {} },
  'next/link': { default: ({ prefetch, replace, scroll, ...p }) => h('a', p) }, 'next/image': { default: Img }, 'next/form': { default: ({ ...p }) => h('form', p) }, 'next/dynamic': { default: () => NOTHING },
  'next-themes': { useTheme: () => ({ theme: 'light', resolvedTheme: 'light', setTheme() {} }), ThemeProvider: ({ children }) => children },
  'next/navigation': proxy(() => () => proxy(() => () => {})),
  'embla-carousel-react': { default: () => [() => {}, undefined] }, 'react-textarea-autosize': { default: ({ minRows, maxRows, ...p }) => h('textarea', p) },
  'react-resizable-panels': { Panel, PanelGroup, PanelResizeHandle: PanelHandle, Group: PanelGroup, Separator: PanelHandle },
  'react-use-measure': { default: () => [() => {}, { width: 320, height: 200 }] }, 'usehooks-ts': proxy((k) => (/MediaQuery|Hover/.test(k) ? () => false : () => [undefined, () => {}])),
  '@base-ui/react/use-render': { useRender }, '@base-ui/react/merge-props': { mergeProps }, '@hugeicons/react': { HugeiconsIcon: ({ icon: I, ...p }) => (typeof I === 'function' ? h(I, p) : null) },
  shiki: proxy(() => () => Promise.resolve('')), 'server-only': {}, zod: { z: proxy(() => chain), ...{} }, valibot: proxy(() => chain),
};
const chain = new Proxy(() => chain, { get: (_, k) => (typeof k === 'symbol' ? undefined : chain) });

export function packageFor(id) {
  if (id in fixed) { const f = fixed[id]; if (!('__esModule' in f)) f.__esModule = true; return f; }
  let m;
  if ((m = /^@radix-ui\/react-([\w-]+)$/.exec(id))) return family(pascal(m[1]));
  if (/^@base-ui(-components)?\/react$/.test(id)) return proxy((k) => (k === 'useRender' ? useRender : k === 'mergeProps' ? mergeProps : parts(k)));
  if ((m = /^@base-ui(?:-components)?\/react\/([\w-]+)$/.exec(id))) return family(pascal(m[1]));
  if ((m = /^(?:motion|framer-motion)(\/.*)?$/.exec(id))) return motionPackage;
  if (id === 'lucide-react' || id === '@tabler/icons-react' || /^react-icons/.test(id) || id === '@remixicon/react' || id === '@radix-ui/react-icons' || /^@heroicons/.test(id) || id === '@phosphor-icons/react' || /^@hugeicons\/core/.test(id)) return iconSet(/hugeicons/.test(id) ? 'hugeicons' : /phosphor/.test(id) ? 'phosphor' : 'lucide');
  if (/^date-fns/.test(id)) return dates;
  if ((m = /^@shadcn\/react\/([\w-]+)$/.exec(id))) return family(pascal(m[1]));
  if (/\/react\/([\w-]+)$/.test(id) && RADIX.test(pascal(id.split('/').pop()))) return family(pascal(id.split('/').pop()));
  return generic(id);
}
export { cn, Fragment };
