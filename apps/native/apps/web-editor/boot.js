import init from './app.js'

const TOKEN = 'sheet-token'
const EXPIRES = 'sheet-expires'
const WEEK = 7 * 24 * 60 * 60 * 1000
const file = document.querySelector('script[data-wasm]').dataset
const find = (id) => document.getElementById(id)
const megabytes = (bytes) => (bytes / 1048576).toFixed(0)

let failed = false
let pairing = false
let received = 0

function show(id) {
  find('boot').hidden = false
  for (const screen of ['pair', 'loading', 'failed']) find(screen).hidden = screen !== id
}

function fail(reason) {
  failed = true
  find('reason').textContent = reason
  show('failed')
}

function progress() {
  const total = Number(file.bytes)
  find('bar').firstElementChild.style.width = `${Math.min(100, (received / total) * 100)}%`
  find('progress').textContent = received < total ? `Downloading the editor, ${megabytes(received)} of ${megabytes(total)} MB` : 'Starting…'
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

async function download() {
  const response = await fetch(file.wasm)
  if (!response.ok) throw new Error(`The editor could not be downloaded (HTTP ${response.status}). Reload the page to try again.`)
  const counted = response.body.pipeThrough(new TransformStream({
    transform(chunk, out) {
      received += chunk.byteLength
      if (!pairing) progress()
      out.enqueue(chunk)
    },
  }))
  return WebAssembly.compileStreaming(new Response(counted, { headers: { 'Content-Type': 'application/wasm' } }))
}

function forget(token) {
  if (localStorage.getItem(TOKEN) !== token) return
  localStorage.removeItem(TOKEN)
  localStorage.removeItem(EXPIRES)
}

function watchSession(token, expiresAt) {
  window.sheetPage.unpair = () => forget(token)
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

/** False once the desktop has said this browser may not come in. */
async function stillPaired(token) {
  const stop = new AbortController()
  try {
    const response = await fetch('/library', { headers: { Authorization: `Bearer ${token}`, 'X-Sheet-Sync': '1' }, cache: 'no-store', signal: AbortSignal.any([stop.signal, AbortSignal.timeout(8000)]) })
    return response.status !== 403
  } catch {
    return true
  } finally {
    stop.abort()
  }
}

function askForCode() {
  pairing = true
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
          localStorage.setItem(EXPIRES, String(expiresAt))
          localStorage.setItem(TOKEN, token)
          watchSession(token, expiresAt)
          pairing = false
          if (!failed) {
            show('loading')
            progress()
          }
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
  if (token && await stillPaired(token)) return watchSession(token, expiresAt)
  if (token) forget(token)
  if (link) {
    window.sheetPublic = `/public/${link[1]}/${link[2]}`
    return
  }
  await askForCode()
}

/** The editor calls these: `ready` once it draws, `fail` if the graphics card stops. */
window.sheetPage = { ready: () => { if (!failed) find('boot').hidden = true }, fail }
find('failed').querySelector('form').addEventListener('submit', (event) => {
  event.preventDefault()
  location.reload()
})

show('loading')
try {
  await checkGraphics()
  const editor = download()
  editor.catch(() => {})
  await enter()
  await init({ module_or_path: await editor })
} catch (error) {
  fail(error instanceof Error && error.message ? error.message : 'The editor stopped while starting. Reload the page to try again.')
}
