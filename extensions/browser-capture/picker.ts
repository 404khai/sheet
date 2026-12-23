type Area = 'element' | 'viewport' | 'page'

interface Panel {
  host: HTMLElement
  // The element the person picked, read by measurePage.
  picked: Element | null
  busy(text: string): void
  done(text: string): void
  fail(text: string): void
  // Screenshots must not show the panel itself.
  show(visible: boolean): Promise<void>
  close(): void
}

interface Window {
  sheetPanel?: Panel
  // How a save ended after its panel was closed.
  sheetLastSave?: string
}

// Lets a person point at part of the page. Runs in the extension's isolated world; the page cannot reach
// into the closed shadow root, and made-up events are ignored.
function openPicker() {
  if (window.sheetPanel) return window.sheetPanel.close()
  const mac = /Mac/.test(navigator.platform)
  const host = document.createElement('sheet-capture')
  host.popover = 'manual'
  const root = host.attachShadow({ mode: 'closed' })
  root.innerHTML = `
    <style>
      :host {
        all: initial !important; position: fixed !important; inset: 0 !important; width: 100vw !important; height: 100vh !important;
        max-width: none !important; max-height: none !important; border: 0 !important; overflow: hidden !important;
        background: none !important; color-scheme: light dark !important; pointer-events: none !important;
      }
      :host([data-hidden]) { visibility: hidden !important }
      * { box-sizing: border-box }
      #cover { position: absolute; inset: 0; cursor: crosshair; outline: 0; pointer-events: auto }
      #cover[hidden], #outline[hidden], button[hidden], #spinner[hidden], #choices[hidden] { display: none }
      #outline { position: absolute; border-radius: 2px; box-shadow: 0 0 0 2px #2563eb, 0 0 0 3px #fff9; background: #2563eb14; pointer-events: none }
      #name {
        position: absolute; left: -2px; bottom: calc(100% + 6px); max-width: 320px; padding: 2px 7px; border-radius: 6px;
        overflow: hidden; background: #2563eb; color: #fff; font: 500 11px/16px system-ui, sans-serif; white-space: nowrap;
        text-overflow: ellipsis; font-variant-numeric: tabular-nums;
      }
      #name.inside { bottom: auto; top: 6px; left: 6px }
      #bar {
        --ink: light-dark(#171717, #e5e5e5); --muted: light-dark(#5c5c59, #a1a1a1); --edge: light-dark(#17171714, #ffffff1f);
        position: absolute; left: 50%; bottom: 20px; transform: translateX(-50%); display: flex; align-items: center; gap: 10px;
        max-width: calc(100vw - 24px); min-height: 48px; padding: 7px 7px 7px 14px; border-radius: 14px; background: light-dark(#fff, #212121);
        box-shadow: 0 0 0 1px var(--edge), 0 8px 28px #0003; color: var(--ink); font: 13px/18px system-ui, sans-serif; pointer-events: auto;
        user-select: none;
      }
      #text { min-width: 0; overflow-wrap: anywhere }
      #bar[data-state=error] #text { color: light-dark(#b91c1c, #f87171); max-width: 420px }
      #choices { display: flex; align-items: center; gap: 6px }
      #keys { display: flex; align-items: center; gap: 5px; margin-right: 6px; color: var(--muted); white-space: nowrap }
      kbd { display: inline-block; min-width: 20px; padding: 0 4px; border-radius: 5px; background: var(--edge); font: inherit; font-size: 12px; text-align: center }
      button {
        height: 34px; padding: 0 12px; border: 0; border-radius: 9px; background: var(--edge); color: inherit; font: inherit;
        font-weight: 500; white-space: nowrap; cursor: pointer;
      }
      button:active { transform: scale(.97) }
      button:focus-visible { outline: 2px solid light-dark(#2563eb, #4d8dff); outline-offset: 1px }
      #close { display: grid; place-items: center; width: 34px; padding: 0; background: none; color: var(--muted) }
      @media (hover: hover) { button:hover { background: light-dark(#17171724, #ffffff33) } #close:hover { background: var(--edge); color: inherit } }
      #spinner { width: 16px; height: 16px; border: 2px solid var(--edge); border-top-color: currentColor; border-radius: 50%; animation: turn .8s linear infinite }
      @keyframes turn { to { transform: rotate(1turn) } }
      @media (prefers-reduced-motion: reduce) { #spinner { animation-duration: 4s } button:active { transform: none } }
      @media (max-width: 640px) { #keys { display: none } }
    </style>
    <div id="cover" tabindex="-1"></div>
    <div id="outline" hidden><span id="name"></span></div>
    <div id="bar" role="dialog" aria-label="Sheet Web Capture">
      <span id="spinner" hidden></span>
      <span id="text" role="status">Click what to save</span>
      <span id="choices">
        <span id="keys"><kbd>↑</kbd>bigger <kbd>↓</kbd>smaller</span>
        <button id="viewport">Viewport</button>
        <button id="page" title="${mac ? '⌘' : 'Ctrl'} Enter">Full page</button>
      </span>
      <button id="again" hidden>Try again</button>
      <button id="close" aria-label="Close" title="Esc">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="m4 4 8 8M12 4l-8 8"/></svg>
      </button>
    </div>`
  const part = <T extends HTMLElement>(id: string) => root.getElementById(id) as T
  const [cover, outline, name, bar, text, choices, spinner, again] =
    ['cover', 'outline', 'name', 'bar', 'text', 'choices', 'spinner', 'again'].map(part) as [HTMLElement, HTMLElement, HTMLElement, HTMLElement, HTMLElement, HTMLElement, HTMLElement, HTMLElement]
  const focused = document.activeElement
  const inside: Element[] = []
  let state: 'pick' | 'busy' | 'done' | 'error' = 'pick'
  let pointer: { x: number; y: number } | undefined
  let hit: Element | null = null
  let last: Area = 'element'
  let frame = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  const parentOf = (el: Element) => el.assignedSlot || el.parentElement || (el.getRootNode() as ShadowRoot).host || null
  // Look through the cover, and through open shadow roots, at what the page shows there.
  function under(x: number, y: number) {
    let scope: Document | ShadowRoot = document
    let found: Element | null = null
    while (true) {
      const next: Element | undefined = scope.elementsFromPoint(x, y).find(el => el !== host)
      if (!next || next === found) break
      found = next
      if (!next.shadowRoot) break
      scope = next.shadowRoot
    }
    return found?.closest('svg') ?? found
  }
  function draw() {
    const el = panel.picked
    if (el && !el.isConnected) panel.picked = null
    outline.hidden = !panel.picked || state === 'done'
    if (!el || outline.hidden) return
    const r = el.getBoundingClientRect()
    outline.style.cssText = `left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px`
    name.textContent = `${el.localName} ${Math.round(r.width)} × ${Math.round(r.height)}`
    name.className = r.top < 28 ? 'inside' : ''
  }
  function track() {
    cancelAnimationFrame(frame)
    frame = requestAnimationFrame(() => {
      if (state === 'pick' && pointer) {
        const el = under(pointer.x, pointer.y)
        // Keep a choice made with the arrow keys until the pointer reaches something else.
        if (el !== hit) {
          hit = panel.picked = el
          inside.length = 0
        }
      }
      draw()
    })
  }
  function set(next: typeof state, message: string) {
    clearTimeout(timer)
    state = next
    bar.dataset.state = host.dataset.state = next
    text.textContent = message
    choices.hidden = next !== 'pick'
    spinner.hidden = next !== 'busy'
    again.hidden = next !== 'error'
    cover.hidden = next === 'done'
    draw()
  }
  function start(area: Area) {
    if (area === 'element' && !panel.picked) return
    if (area !== 'element') panel.picked = null
    last = area
    set('busy', 'Saving to Sheet')
    chrome.runtime.sendMessage({ capture: area })
  }
  // Give focus back to the page, unless the person has already moved it.
  function release() {
    if (focused instanceof HTMLElement && [host, document.body, null].includes(document.activeElement as HTMLElement | null)) focused.focus({ preventScroll: true })
  }
  const stop = (event: Event) => {
    event.preventDefault()
    event.stopImmediatePropagation()
  }
  function key(event: KeyboardEvent) {
    if (!event.isTrusted) return
    if (event.key === 'Escape') {
      stop(event)
      return panel.close()
    }
    if (state !== 'pick') return
    const el = panel.picked
    if (event.key === 'Enter') {
      if (event.metaKey || event.ctrlKey) start('page')
      // Enter on a button in the bar presses it.
      else if (root.activeElement instanceof HTMLButtonElement) return
      else start('element')
    } else if (event.key === 'ArrowUp' && el) {
      const up = parentOf(el)
      if (up) {
        inside.push(el)
        panel.picked = up
      }
      draw()
    } else if (event.key === 'ArrowDown' && el) {
      panel.picked = inside.pop() ?? [...(el.shadowRoot ?? el).children].find(child => child.checkVisibility() && child.getBoundingClientRect().width) ?? el
      draw()
    } else return
    stop(event)
  }
  const panel: Panel = {
    host,
    picked: null,
    busy: message => set('busy', message),
    done(message) {
      set('done', message)
      release()
      timer = setTimeout(() => panel.close(), 4000)
    },
    fail: message => set('error', message),
    show: visible => {
      host.toggleAttribute('data-hidden', !visible)
      return new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
    },
    close() {
      if (state === 'busy') chrome.runtime.sendMessage({ cancel: true })
      clearTimeout(timer)
      cancelAnimationFrame(frame)
      removeEventListener('keydown', key, true)
      removeEventListener('scroll', track, true)
      removeEventListener('resize', track)
      const held = state !== 'done' || document.activeElement === host
      host.remove()
      delete window.sheetPanel
      if (held) release()
    },
  }
  cover.addEventListener('pointermove', event => {
    pointer = { x: event.clientX, y: event.clientY }
    track()
  })
  cover.addEventListener('click', event => {
    if (!event.isTrusted || state !== 'pick') return
    pointer = { x: event.clientX, y: event.clientY }
    const el = under(event.clientX, event.clientY)
    if (el !== hit) hit = panel.picked = el
    start('element')
  })
  for (const area of ['viewport', 'page'] as const) part(area).addEventListener('click', event => event.isTrusted && start(area))
  again.addEventListener('click', event => {
    if (!event.isTrusted) return
    if (last === 'element' && !panel.picked) set('pick', 'Click what to save')
    else start(last)
  })
  part('close').addEventListener('click', event => event.isTrusted && panel.close())
  addEventListener('keydown', key, true)
  addEventListener('scroll', track, true)
  addEventListener('resize', track)
  // An open modal dialog makes everything outside it inert, including this.
  ;([...document.querySelectorAll(':modal')].pop() ?? document.documentElement).append(host)
  host.showPopover()
  set('pick', window.sheetLastSave ? `Last save: ${window.sheetLastSave} · Click what to save` : 'Click what to save')
  delete window.sheetLastSave
  cover.focus({ preventScroll: true })
  window.sheetPanel = panel
}
