function mountSheetPrototype(
  find = (selector = "") => document.querySelectorAll(selector),
  theme = document.documentElement,
) {
  const attr = "data-sheet-interactions", id = "data-sheet-play-id";
  const items = Array.from(find("[" + id + "]"));
  const nodes = new Map(items.map(node => [node.getAttribute(id), node]));
  const frames = items.filter(node => node.hasAttribute("data-sheet-play-frame"));
  const history = items.slice(0, 0);
  const abort = new AbortController(), options = { signal: abort.signal };
  const actions = new Map();
  let current = frames.find(node => !node.hasAttribute("hidden"));
  let scheduleDelayed = () => {};
  let mode = "";
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) if (entry.isIntersecting) fire(entry.target, "scrollInto");
  });

  function select(frame = nodes.get(""), transition = "instant") {
    if (!frame) return;
    if (!frames.includes(frame)) {
      frame.scrollIntoView({ block: "nearest" });
      return;
    }
    for (const item of frames) item.toggleAttribute("hidden", item !== frame);
    current = frame;
    if (mode) current.setAttribute("data-theme", mode);
    window.scrollTo(0, 0);
    scheduleDelayed();
    document.dispatchEvent(new CustomEvent("sheet-play:navigate", {
      detail: { frame: frame.getAttribute(id), trail: history.slice(-128).map(item => item.getAttribute(id)) },
    }));
    if (transition !== "instant" && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
      const from = transition === "dissolve" ? { opacity: 0 } : { transform: "translateX(16%)", opacity: .4 };
      frame.animate([from, { transform: "translateX(0)", opacity: 1 }], { duration: 220, easing: "ease-out" });
    }
  }

  function run(action = { kind: "", target: "", frame: "", transition: "instant", name: "", value: "",
    class: "", mode: "", url: "", instance: "", prop: "" }, source = items[0], event = new Event("")) {
    const node = nodes.get(action.target);
    switch (action.kind) {
      case "navigate": {
        const frame = nodes.get(action.frame);
        let from = current ?? source;
        while (!current && from.parentElement?.hasAttribute(id)) from = from.parentElement;
        if (frame && from !== frame) history.push(from);
        select(frame, action.transition);
        break;
      }
      case "back": select(history.pop()); break;
      case "setAttribute": {
        const key = action.name.toLowerCase();
        if (!/^(?:(?:data|aria)-[a-z0-9_-]+|open|hidden|checked|disabled|value)$/.test(key) || key.startsWith("data-sheet-")) break;
        if (node instanceof HTMLInputElement && key === "checked") node.checked = action.value !== null;
        if ((node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement) && key === "value") node.value = action.value ?? "";
        if (action.value === null) node?.removeAttribute(key);
        else node?.setAttribute(key, action.value);
        break;
      }
      case "setVariant": {
        const prop = action.prop.replace(/[A-Z]/g, letter => "-" + letter.toLowerCase());
        if (/^[a-z][a-z0-9_-]*$/.test(prop) && !prop.startsWith("sheet-")) {
          nodes.get(action.instance)?.setAttribute("data-" + prop, action.value);
        }
        break;
      }
      case "toggleClass": if (/^\S+$/.test(action.class)) node?.classList.toggle(action.class); break;
      case "setVariableMode":
        mode = action.mode;
        (current ?? theme).setAttribute("data-theme", mode);
        break;
      case "playAnimation":
        if (node instanceof HTMLElement || node instanceof SVGElement) {
          node.style.animationName = "none";
          void node.getBoundingClientRect();
          node.style.animationName = action.name;
        }
        break;
      case "openUrl":
        if (event.isTrusted && /^(?:https?:\/\/|mailto:)\S+$/.test(action.url)) open(action.url, "_blank", "noopener,noreferrer");
        break;
      case "scrollTo": node?.scrollIntoView({ block: "nearest" }); break;
    }
  }

  function fire(source = items[0], kind = "", event = new Event("")) {
    for (const interaction of actions.get(source) || []) {
      const trigger = interaction.trigger;
      if (trigger.kind === kind && (kind !== "keyDown" || (event instanceof KeyboardEvent && trigger.key === event.key))) {
        if (kind === "click" && /^(navigate|back|openUrl)$/.test(interaction.action.kind)) event.preventDefault();
        run(interaction.action, source, event);
      }
    }
  }

  // Controls without interactions of their own say what they are with role, data-state and
  // aria-controls. `controls.rs` reads them the same way for the canvas.
  const pairs = [["open", "closed"], ["checked", "unchecked"], ["on", "off"], ["active", "inactive"]];
  const get = (node = items[0], name = "") => node.getAttribute(name) ?? "";
  const pairOf = (node = items[0]) => pairs.find(pair => pair.includes(get(node, "data-state")));
  function ariaState(node = items[0]) {
    if (node instanceof HTMLInputElement) return "";
    const role = get(node, "role");
    const name = /^(switch|checkbox|radio|menuitemcheckbox|menuitemradio)$/.test(role) ? "aria-checked"
      : /^(tab|option)$/.test(role) ? "aria-selected" : "aria-pressed";
    return /^(true|false|mixed)$/.test(get(node, name)) ? name : "";
  }
  const isOn = (node = items[0]) => pairOf(node) ? pairOf(node)?.[0] === get(node, "data-state") : get(node, ariaState(node)) === "true";
  const isShut = (node = items[0]) => node.hasAttribute("hidden") || get(node, "data-state") === "closed";
  const within = (node = items[0], selector = "") => Array.from(node.querySelectorAll(selector));
  const isControl = (node = items[0]) => get(node, "aria-controls") !== "" || ((!!pairOf(node) || !!ariaState(node))
    && (/^(checkbox|switch|radio|option|tab|menuitemcheckbox|menuitemradio)$/.test(get(node, "role")) || node.hasAttribute("aria-pressed")));
  const around = (node = items[0], test = "") => node.parentElement?.closest(test) ?? null;
  // The nearest element so named, since a copied layer keeps its names.
  function targetOf(trigger = items[0]) {
    const name = get(trigger, "aria-controls");
    if (!name) return null;
    for (let at = trigger.parentElement; at; at = at.parentElement) {
      const found = at.querySelector("[id=" + CSS.escape(name) + "]");
      if (found) return found;
    }
    return null;
  }
  const triggersOf = (target = items[0]) => items.filter(node => node.hasAttribute("aria-expanded")
    && get(node, "aria-controls") === target.id && targetOf(node) === target);

  function turn(node = items[0], to = false) {
    const pair = pairOf(node);
    if (!pair) {
      const state = ariaState(node);
      if (state) node.setAttribute(state, String(to));
      if (node.hasAttribute("aria-expanded")) node.setAttribute("aria-expanded", String(to));
      return;
    }
    const stack = [node];
    for (let part = stack.pop(); part; part = stack.pop()) {
      if (part !== node && isControl(part)) continue;
      if (pairOf(part) === pair) {
        part.setAttribute("data-state", to ? pair[0] : pair[1]);
        for (const name of ["aria-checked", "aria-pressed", "aria-selected", "aria-expanded"]) {
          if (part.hasAttribute(name)) part.setAttribute(name, String(to));
        }
      }
      if (pair[0] !== "open") stack.push(...Array.from(part.children));
    }
  }

  // Puts what opened beside its control, or a dialog in the middle of the frame.
  function place(trigger = items[0], target = items[0]) {
    if (!(target instanceof HTMLElement) || getComputedStyle(target).position !== "absolute") return;
    // Measured at rest, not at the start of the animation it opens with.
    const moving = target.style.animation;
    target.style.animation = "none";
    const box = target.offsetParent ?? document.documentElement, base = box.getBoundingClientRect();
    const modal = get(target, "aria-modal") === "true";
    const frame = current ?? trigger.closest("[" + id + "]:not([" + id + "] [" + id + "])") ?? trigger;
    const [at, size] = [(modal ? frame : trigger).getBoundingClientRect(), target.getBoundingClientRect()];
    const side = get(target, "data-side"), align = /^(listbox|menu)$/.test(get(target, "role")) ? "start" : get(target, "data-align");
    const along = (from = 0, length = 0, own = 0) => align === "center" ? from + (length - own) / 2 : align === "end" ? from + length - own : from;
    let [x, y] = [along(at.left, at.width, size.width), along(at.top, at.height, size.height)];
    if (modal) [x, y] = [at.left + (at.width - size.width) / 2, at.top + (at.height - size.height) / 2];
    else if (side === "right") x = at.right;
    else if (side === "left") x = at.left - size.width;
    else if (side === "top") y = at.top - size.height - 4;
    else y = at.bottom + 4;
    target.style.inset = "auto";
    target.style.margin = "0";
    target.style.left = x - base.left - box.clientLeft + "px";
    target.style.top = y - base.top - box.clientTop + "px";
    if (get(target, "role") === "listbox") target.style.minWidth = at.width + "px";
    target.style.animation = moving;
  }

  function openTo(target = items[0], to = false) {
    const motion = () => getComputedStyle(target).animationName, was = motion();
    if (pairOf(target)?.[0] === "open") target.setAttribute("data-state", to ? "open" : "closed");
    const now = to ? "none" : motion();
    // Its closing animation plays first.
    const ends = now === "none" || now === was ? [] : target.getAnimations().filter(a => a.effect?.getComputedTiming().endTime !== Infinity);
    if (ends.length) Promise.allSettled(ends.map(a => a.finished)).then(() => { if (get(target, "data-state") === "closed") target.setAttribute("hidden", ""); });
    else target.toggleAttribute("hidden", !to);
    const panel = !target.hasAttribute("data-side");
    for (const trigger of triggersOf(target)) {
      turn(trigger, to);
      if (to && !panel) place(trigger, target);
      if (panel) for (let part = trigger.parentElement; part; part = part.parentElement) {
        if (pairOf(part)?.[0] === "open") turn(part, to);
        if (part.contains(target)) break;
      }
    }
    const input = target.querySelector("[cmdk-input]");
    if (!to && input instanceof HTMLInputElement && input.value) {
      input.value = "";
      for (const node of within(target, "[role=option][hidden],[cmdk-group][hidden]")) node.removeAttribute("hidden");
    }
  }

  function pick(trigger = items[0], option = items[0]) {
    if (get(trigger, "role") !== "combobox") return;
    const texts = (root = items[0]) => {
      const out = [], walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      while (walk.nextNode()) {
        const text = walk.currentNode;
        if (text.nodeValue?.trim() && !text.parentElement?.closest("svg,[hidden]")) out.push(text);
      }
      return out;
    };
    const label = texts(option).map(text => text.nodeValue).join("").trim();
    if (trigger instanceof HTMLInputElement) trigger.value = label;
    else if (texts(trigger)[0]) texts(trigger)[0].nodeValue = label;
    for (const node of [trigger, ...within(trigger, "[data-placeholder]")]) node.removeAttribute("data-placeholder");
  }

  function press(hit = items[0]) {
    const chain = [];
    for (let at = hit.closest("[" + id + "]"); at; at = at.parentElement) if (at.hasAttribute(id)) chain.push(at);
    if (chain.some(node => node.hasAttribute("disabled") || node.hasAttribute("inert") || get(node, "data-disabled") === "true" || get(node, "aria-disabled") === "true")) return;
    for (const node of chain) {
      const role = get(node, "role"), stateful = !!pairOf(node) || !!ariaState(node);
      if (/^(checkbox|switch|menuitemcheckbox)$/.test(role) && stateful) turn(node, !isOn(node));
      else if (/^(radio|menuitemradio)$/.test(role) && stateful) {
        const group = around(node, "[role=radiogroup],[role=group]") || (role === "menuitemradio" ? around(node, "[role=menu]") : null);
        for (const item of group ? within(group, "[role=" + role + "]") : [node]) turn(item, item === node);
      } else if (role === "tab" && isControl(node)) {
        const tabs = around(node, "[role=tablist]");
        for (const tab of tabs ? within(tabs, "[role=tab]") : [node]) {
          turn(tab, tab === node);
          targetOf(tab)?.toggleAttribute("hidden", tab !== node);
        }
      } else if (role === "option") {
        const options = around(node, "[role=listbox]"), popup = around(node, "[data-side]");
        if (stateful && options) {
          if (get(options, "aria-multiselectable") === "true") turn(node, !isOn(node));
          else for (const item of within(options, "[role=option]")) turn(item, item === node);
        }
        if (popup) for (const trigger of triggersOf(popup)) pick(trigger, node);
      } else if (role === "menuitem") {
        const sub = targetOf(node);
        if (sub) openTo(sub, true);
      } else if (stateful && node.hasAttribute("aria-pressed")) {
        const to = !isOn(node), group = around(node, "[data-type]");
        if (to && group && get(group, "data-type") === "single") for (const item of within(group, "[aria-pressed]")) if (item !== node) turn(item, false);
        turn(node, to);
      } else {
        const target = targetOf(node);
        if (!target) continue;
        const to = isShut(target), group = around(node, "[data-type]");
        if (to && !target.hasAttribute("data-side") && group && get(group, "data-type") === "single") {
          for (const item of within(group, "[aria-expanded]")) {
            const panel = item !== node && isOn(item) ? targetOf(item) : null;
            if (panel && !panel.hasAttribute("data-side")) openTo(panel, false);
          }
        }
        openTo(target, to);
      }
      if (role === "option" || (role.startsWith("menuitem") && !targetOf(node))) {
        for (let at = node.parentElement; at && get(at, "aria-modal") !== "true"; at = at.parentElement) {
          if (at.hasAttribute("data-side") && triggersOf(at).length) openTo(at, false);
        }
      }
      break;
    }
    for (const popup of items) {
      if (!popup.hasAttribute("data-side") || isShut(popup) || chain.includes(popup) || getComputedStyle(popup).position !== "absolute") continue;
      const triggers = triggersOf(popup);
      if (triggers.length && !triggers.some(node => chain.includes(node))) openTo(popup, false);
    }
  }

  if (items.some(isControl)) {
    // A panel already open, such as an accordion's, did not just open.
    for (const node of items) if (node.id && get(node, "data-state") === "open" && !node.hasAttribute("data-side")) {
      for (const motion of node.getAnimations()) if (motion.effect?.getComputedTiming().endTime !== Infinity) motion.finish();
    }
    const authored = (node = items[0]) => {
      for (let at = node.closest("[" + id + "]"); at; at = at.parentElement) {
        if ((actions.get(at) || []).some(entry => entry.trigger.kind === "click")) return true;
      }
      return false;
    };
    document.addEventListener("click", event => {
      if (event.target instanceof Element && !authored(event.target)) press(event.target);
    }, options);
    const hovers = items.filter(node => node.hasAttribute("aria-expanded")).map(node => ({ node, target: targetOf(node) }))
      .filter(({ node, target }) => target && (get(target, "role") === "tooltip" || get(node, "role") === "menuitem"));
    if (hovers.length) document.addEventListener("pointerover", event => {
      const over = event.target;
      if (over instanceof Element) for (const { node, target } of hovers) {
        const to = node.contains(over) || !!target?.contains(over);
        if (target && to === isShut(target) && getComputedStyle(target).position !== "static") openTo(target, to);
      }
    }, options);
    document.addEventListener("input", event => {
      const input = event.target;
      if (!(input instanceof HTMLInputElement) || get(input, "role") !== "combobox") return;
      let options = null;
      for (let at = input.parentElement; at && !options; at = at.parentElement) options = at.querySelector("[role=listbox]");
      if (!options) return;
      const text = input.value.trim().toLowerCase();
      for (const node of within(options, "[role=option]")) node.toggleAttribute("hidden", !node.textContent?.toLowerCase().includes(text));
      for (const node of within(options, "[cmdk-group]")) node.toggleAttribute("hidden", !node.querySelector("[role=option]:not([hidden])"));
    }, options);
  }

  document.addEventListener("sheet-play:restore-frame", event => {
    if (event instanceof CustomEvent) {
      const frame = nodes.get(event.detail?.frame);
      const trail = event.detail?.trail;
      if (Array.isArray(trail)) {
        history.length = 0;
        for (const key of trail.slice(-128)) {
          const previous = nodes.get(key);
          if (previous && frames.includes(previous)) history.push(previous);
        }
      }
      if (frame && frames.includes(frame)) select(frame);
    }
  }, options);
  const events = new Map([
    ["click", "click"], ["hoverIn", "pointerenter"], ["hoverOut", "pointerleave"],
    ["press", "pointerdown"], ["release", "pointerup"], ["focus", "focus"], ["blur", "blur"], ["keyDown", "keydown"],
  ]);
  for (const node of items) {
    const raw = node.getAttribute(attr);
    if (raw === null) continue;
    let interactions;
    try { interactions = JSON.parse(raw); } catch { continue; }
    if (!Array.isArray(interactions)) continue;
    interactions = interactions.filter(entry => entry?.trigger && entry?.action);
    actions.set(node, interactions);
    if (interactions.some(entry => entry.trigger.kind === "click")
        && !node.matches("a[href],button,input,textarea,select,summary")) {
      if (!node.hasAttribute("tabindex")) node.setAttribute("tabindex", "0");
      if (!node.hasAttribute("role")) node.setAttribute("role", "button");
      node.addEventListener("keydown", event => {
        if (event.target === node && event instanceof KeyboardEvent && !event.repeat && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          fire(node, "click", event);
        }
      }, options);
    }
    for (const kind of new Set(interactions.map(entry => entry.trigger.kind))) {
      const eventName = events.get(kind);
      if (eventName) node.addEventListener(eventName, event => fire(node, kind, event), options);
      if (kind === "scrollInto") observer.observe(node);
    }
  }
  for (const node of items) {
    if (get(node, "role") !== "switch" || !isControl(node) || node.matches("a[href],button,input,textarea,select,summary")) continue;
    if (!node.hasAttribute("tabindex")) node.setAttribute("tabindex", "0");
    const own = actions.get(node) || [];
    if (!own.some(entry => entry.trigger.kind === "click" || (entry.trigger.kind === "keyDown" && entry.trigger.key === " "))) {
      node.addEventListener("keydown", event => {
        if (event.target === node && event instanceof KeyboardEvent && !event.repeat && event.key === " ") {
          event.preventDefault();
          press(node);
        }
      }, options);
    }
  }
  let delayed = new AbortController();
  scheduleDelayed = () => {
    delayed.abort();
    delayed = new AbortController();
    for (const node of items) {
      if (current && node !== current && !current.contains(node)) continue;
      for (const entry of actions.get(node) || []) if (entry.trigger.kind === "afterDelay") {
        const timer = window.setTimeout(() => {
          if (!node.closest("[hidden]")) run(entry.action, node);
        }, entry.trigger.ms);
        delayed.signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
      }
    }
  };
  scheduleDelayed();
  return () => {
    abort.abort();
    delayed.abort();
    observer.disconnect();
  };
}
