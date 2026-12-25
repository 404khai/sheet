import init from './app.js'

const TOKEN = 'sheet-token'
const EXPIRES = 'sheet-expires'
const WEEK = 7 * 24 * 60 * 60 * 1000
const file = document.querySelector('script[data-wasm]').dataset
const find = (id) => document.getElementById(id)
const KEPT = 'sheet-kept'
const PROGRAM = 'sheet-program'

let failed = false
let owner = null

function show(id) {
  find('boot').hidden = false
  for (const screen of ['pair', 'loading', 'failed']) find(screen).hidden = screen !== id
}

function fail(reason) {
  failed = true
  find('reason').textContent = reason
  show('failed')
}

function browserName() {
  const agent = navigator.userAgent
  const name = [['Edg/', 'Edge'], ['OPR/', 'Opera'], ['Firefox/', 'Firefox'], ['Chrome/', 'Chrome'], ['Safari/', 'Safari']].find(([mark]) => agent.includes(mark))?.[1] ?? 'Browser'
  const system = [['iPhone', 'iPhone'], ['iPad', 'iPad'], ['Android', 'Android'], ['Mac', 'macOS'], ['Windows', 'Windows'], ['CrOS', 'ChromeOS'], ['Linux', 'Linux']].find(([mark]) => agent.includes(mark))?.[1]
  return system ? `${name} on ${system}` : name
}

async function checkGraphics() {
  const enable = 'Turn on hardware acceleration in the browser’s settings, or open this page in a current version of Chrome, Edge or Safari.'
  if (!window.isSecureContext) throw new Error('Sheet needs a secure page. Open its https:// address.')
  if (!navigator.gpu) throw new Error(`This browser has no WebGPU, which Sheet draws with. ${enable}`)
  const adapter = await navigator.gpu.requestAdapter().catch(() => null)
  if (!adapter) throw new Error(`This browser’s WebGPU found no graphics card to use. ${enable}`)
}

/** The program, from the network only the first time. The browser's own cache comes first because
 *  it keeps the compiled code too, but it may refuse a file this large, so a copy is kept as well. */
async function load() {
  const cached = await fetch(file.wasm, { cache: 'only-if-cached', mode: 'same-origin' }).catch(() => null)
  if (cached?.ok) return WebAssembly.compileStreaming(cached)
  const store = await caches.open(PROGRAM).catch(() => null)
  const held = await store?.match(file.wasm).catch(() => null)
  if (held) return WebAssembly.compileStreaming(held)
  const response = await fetch(file.wasm)
  if (!response.ok) throw new Error(`Sheet could not be loaded (HTTP ${response.status}). Reload the page to try again.`)
  if (store) keepProgram(store, response.clone())
  return WebAssembly.compileStreaming(response)
}

async function keepProgram(store, response) {
  try {
    const older = await store.keys()
    await store.put(file.wasm, response)
    for (const request of older) await store.delete(request)
  } catch {}
}

/** What this page was last shown, so the next visit starts with it. It goes with the pairing. */
const kept = {
  store: null,
  ended: false,
  open() { return this.store ??= this.find(owner) },
  /** Named after the pairing, so one library is never shown to another's. */
  async find(token) {
    const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)))
    const name = `${KEPT}-${Array.from(bytes, n => n.toString(16).padStart(2, '0')).join('')}`
    await this.drop(name)
    return caches.open(name)
  },
  async drop(except) {
    for (const name of await caches.keys()) if (name.startsWith(KEPT) && name !== except) await caches.delete(name)
  },
  async read(key) {
    try {
      const found = await (await this.open()).match(`/kept/${key}`)
      return found && new Uint8Array(await found.arrayBuffer())
    } catch {}
  },
  async write(key, bytes) {
    // `bytes` is the editor's own memory until it is copied here.
    const body = bytes.slice()
    try {
      const store = await this.open()
      if (!this.ended && localStorage.getItem(TOKEN) === owner) await store.put(`/kept/${key}`, new Response(body))
    } catch {}
  },
  /** Drops what belongs to designs that are no longer listed. */
  async prune(designs) {
    const listed = new Set(designs)
    try {
      const store = await this.open()
      for (const request of await store.keys()) {
        const [, , kind, id] = new URL(request.url).pathname.split('/')
        if ((kind === 'design' || kind === 'thumbnail') && !listed.has(id)) await store.delete(request)
      }
    } catch {}
  },
  async clear() {
    this.store = null
    try { await this.drop() } catch {}
  },
}

/** Requests the editor is sure to make, sent while it is still starting. */
const early = new Map()
function ask(path, token) {
  const headers = { Authorization: `Bearer ${token}`, 'X-Sheet-Sync': '1' }
  const guest = localStorage.getItem('sheet-guest')
  if (guest) headers['X-Sheet-Guest'] = guest
  else if (path !== '/library') return
  const stop = new AbortController()
  const response = fetch(path, { headers, cache: 'no-store', redirect: 'error', signal: stop.signal })
  response.catch(() => {})
  early.set(path, { response, stop })
  return response
}

function forget(token) {
  if (localStorage.getItem(TOKEN) !== token) return
  localStorage.removeItem(TOKEN)
  localStorage.removeItem(EXPIRES)
  return kept.clear()
}

function watchSession(token, expiresAt) {
  owner = token
  window.sheetPage.unpair = () => {
    forget(token)
    // A shared design can still be viewed without being paired.
    location.replace(/^\/d\//.test(location.pathname) ? location.pathname : '/')
  }
  let timer
  function check() {
    clearTimeout(timer)
    const remaining = expiresAt - Date.now()
    if (remaining > 0 && localStorage.getItem(TOKEN) === token) {
      timer = setTimeout(check, Math.min(remaining, WEEK))
      return
    }
    forget(token)
    fail('This session has ended. Pair again to continue.')
    location.replace('/')
  }
  window.addEventListener('pageshow', check)
  document.addEventListener('visibilitychange', check)
  window.addEventListener('storage', event => {
    if (event.key === TOKEN || event.key === null) check()
  })
  check()
}

function askForCode() {
  kept.clear()
  show('pair')
  const form = find('pair').querySelector('form')
  const alert = form.querySelector('[role=alert]')
  const button = form.querySelector('button')
  form.code.focus()
  form.code.addEventListener('input', () => {
    alert.textContent = ''
    const typed = form.code.value.toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 8)
    if (form.code.selectionStart === form.code.value.length) form.code.value = typed.length > 4 ? `${typed.slice(0, 4)}-${typed.slice(4)}` : typed
  })
  return new Promise((paired) => {
    form.addEventListener('submit', async (event) => {
      event.preventDefault()
      if (button.disabled) return
      button.disabled = true
      try {
        const response = await fetch('/pair', { method: 'POST', body: JSON.stringify({ code: form.code.value, name: browserName() }) })
        if (response.ok) {
          const { token, expiresAt: deadline = Date.now() + WEEK } = await response.json()
          const expiresAt = Math.min(deadline, Date.now() + WEEK)
          await kept.clear()
          localStorage.setItem(EXPIRES, String(expiresAt))
          localStorage.setItem(TOKEN, token)
          watchSession(token, expiresAt)
          ask('/library', token)
          if (!failed) show('loading')
          return paired()
        }
        alert.textContent = response.status === 403 ? await response.text() : 'Sheet on your computer is busy or closed. Try again in a moment.'
      } catch {
        alert.textContent = 'Sheet on your computer isn’t answering. Check that it is open.'
      }
      button.disabled = false
      form.code.select()
    })
  })
}

async function enter() {
  let link = /^\/d\/([0-9a-f]{64})\/([\w-]+)$/.exec(location.pathname)
  let token
  let expiresAt
  try {
    token = localStorage.getItem(TOKEN)
    expiresAt = Number(localStorage.getItem(EXPIRES))
    if (token && !(expiresAt > Date.now())) {
      if (link && token.startsWith(`${link[1]}.`)) {
        history.replaceState(null, '', '/')
        link = null
      }
      forget(token)
      token = null
    }
  } catch {
    if (!link) throw new Error('This browser blocks storage for this page, so it can’t stay paired. Allow cookies and site data, then try again.')
    token = null
  }
  if (link && !token?.startsWith(`${link[1]}.`)) {
    window.sheetPublic = `/public/${link[1]}/${link[2]}`
    return
  }
  if (token) {
    watchSession(token, expiresAt)
    const design = link?.[2] ?? /^\/design\/([\w-]+)$/.exec(location.pathname)?.[1]
    if (design) ask(`/design/${design}/live`, token)
    // The editor starts on what is kept while this is answered. It goes back to the code screen by
    // itself when the desktop has removed this browser.
    const answer = ask('/library', token)
    window.sheetPage.library = await kept.read('library')
    answer.then(({ status }) => { if (status === 403) window.sheetPage.unpair() }, () => {})
    return
  }
  await askForCode()
}

/** The editor calls these: `ready` once it draws, `fail` if the graphics card stops. */
window.sheetPage = {
  ready: () => { if (!failed) find('boot').hidden = true },
  fail,
  read: key => kept.read(key),
  write: (key, bytes) => { kept.write(key, bytes) },
  end: () => {
    kept.ended = true
    kept.clear()
  },
  prune: designs => { kept.prune(designs) },
  early: path => {
    const asked = early.get(path)
    early.delete(path)
    return asked
  },
}
find('failed').querySelector('form').addEventListener('submit', (event) => {
  event.preventDefault()
  location.reload()
})

try {
  const [accent, ink] = localStorage.getItem('sheet-accent')?.split(';') ?? []
  if (accent && ink) {
    document.documentElement.style.setProperty('--accent', accent)
    document.documentElement.style.setProperty('--on-accent', ink)
  }
} catch {}
if (location.pathname !== '/') document.documentElement.classList.add('design')
show('loading')
try {
  const editor = load()
  editor.catch(() => {})
  await Promise.all([checkGraphics(), enter()])
  await init({ module_or_path: await editor })
} catch (error) {
  fail(error instanceof Error && error.message ? error.message : 'The editor stopped while starting. Reload the page to try again.')
}
