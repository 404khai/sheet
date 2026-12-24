import { DurableObject } from 'cloudflare:workers'

const privateHeaders = {
  'Cache-Control': 'private, no-store, no-transform',
  'Content-Security-Policy': "default-src 'none'; sandbox",
  'X-Content-Type-Options': 'nosniff',
  'X-Robots-Tag': 'noindex, nofollow',
  'Referrer-Policy': 'no-referrer',
  'Cross-Origin-Resource-Policy': 'same-origin',
}
const pagePolicy = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; font-src 'self'; img-src data: blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
const reply = (status, body = 'Unavailable') => new Response(body, { status, headers: privateHeaders })
const wrong = () => reply(403, 'That code doesn’t match or has expired. Check it in Sheet on your computer.')
const room = (env, name) => env.ROOMS.get(env.ROOMS.idFromName(name))
const maxUpload = 64 * 1024 * 1024

async function digest(value) {
  const data = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(value))
  return Array.from(new Uint8Array(data), n => n.toString(16).padStart(2, '0')).join('')
}

async function asset(env, url, file, type, gzip = false) {
  const source = await env.ASSETS.fetch(new URL(file, url))
  if (!source.ok) return reply(404)
  const headers = new Headers(privateHeaders)
  headers.set('Content-Type', type)
  headers.set('Content-Security-Policy', pagePolicy)
  if (file !== '/index.html') headers.set('Cache-Control', 'public, max-age=86400, no-transform')
  if (gzip) headers.set('Content-Encoding', 'gzip')
  return new Response(source.body, { headers, encodeBody: 'manual' })
}

async function pair(request, env) {
  if (!(await env.PAIR_LIMIT.limit({ key: request.headers.get('CF-Connecting-IP') || 'local' })).success) return reply(429)
  if (!request.headers.has('Content-Length') || Number(request.headers.get('Content-Length')) > 1024) return reply(413)
  const asked = await request.json().catch(() => null)
  if (typeof asked?.code !== 'string' || typeof asked.name !== 'string') return wrong()
  const code = asked.code.toUpperCase().replace(/[^A-Z0-9]/g, '')
  if (!/^[A-HJ-NP-Z2-9]{8}$/.test(code)) return wrong()
  const slot = room(env, `code:${await digest(code)}`)
  const device = await slot.lookup()
  if (!device) return wrong()
  const response = await room(env, device).fetch(request.url, { method: 'POST', body: JSON.stringify({ code, name: asked.name }) })
  if (!response.ok) return response
  const { token } = await response.json()
  if (!/^[\w-]{43}$/.test(token)) return reply(502)
  await slot.used(device)
  return Response.json({ token: `${device}.${token}` }, { headers: privateHeaders })
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url)
    const path = url.pathname
    const get = request.method === 'GET'
    if (get && (path === '/' || /^\/d\/[a-f0-9]{64}\/[\w-]{1,80}$/.test(path))) {
      return asset(env, url, '/index.html', 'text/html; charset=utf-8')
    }
    if (get && path === '/app.js') return asset(env, url, '/app.js.gz', 'text/javascript', true)
    if (get && path === '/app.wasm') return asset(env, url, '/app.wasm.gz', 'application/wasm', true)
    if (get && /^\/font\/[\w.-]+\.ttf$/.test(path)) return asset(env, url, path, 'font/ttf')
    if (get && /^\/shader\/[\w-]+$/.test(path)) return asset(env, url, path, 'text/plain')
    if (path === '/connect' && request.headers.get('Upgrade') === 'websocket') {
      if (!(await env.PAIR_LIMIT.limit({ key: `connect:${request.headers.get('CF-Connecting-IP')}` })).success) return reply(429)
      const key = /^Bearer ([\w-]{43})$/.exec(request.headers.get('Authorization'))
      if (!key) return reply(403)
      const device = await digest(key[1])
      const forward = new Request(request)
      forward.headers.delete('Authorization')
      forward.headers.set('X-Sheet-Device', device)
      return room(env, device).fetch(forward)
    }
    if (!get && request.method !== 'POST') return reply(405)
    if (request.headers.has('Origin') && request.headers.get('Origin') !== url.origin) return reply(403)
    if (request.headers.has('Upgrade')) return reply(400)
    if (!get && path === '/pair') return pair(request, env)
    const guest = /^\/public\/([a-f0-9]{64})\/([\w-]{1,80})\/(image|live)$/.exec(path)
    const owner = /^Bearer ([a-f0-9]{64})\.([\w-]{43})$/.exec(request.headers.get('Authorization'))
    const headers = new Headers()
    for (const name of ['X-Sheet-Image', 'X-Sheet-Guest']) {
      const value = request.headers.get(name)
      if (value) headers.set(name, value)
    }
    if (guest && get) {
      return room(env, guest[1]).fetch(`${url.origin}/public/${guest[2]}/${guest[3]}`, { headers })
    }
    if (!owner) return reply(403)
    const allowed = get ? /^\/(library|image|design\/[\w-]{1,80}\/(live|picture|thumbnail))$/ :
      /^\/(designs|design\/[\w-]{1,80}\/(edit|export|delete|visibility))$/
    if (!allowed.test(path)) return reply(404)
    if (Number(request.headers.get('Content-Length')) > maxUpload) return reply(413)
    headers.set('Authorization', `Bearer ${owner[2]}`)
    return room(env, owner[1]).fetch(url.origin + path, { method: request.method, headers, body: request.body })
  },
}

export class Relay extends DurableObject {
  pending = new Map()
  next = crypto.getRandomValues(new Uint32Array(1))[0]

  constructor(ctx, env) {
    super(ctx, env)
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'))
  }

  async register(device) {
    const current = await this.lookup()
    if (current && current !== device) return false
    const expires = Date.now() + 600000
    await this.ctx.storage.put('pair', { device, expires })
    await this.ctx.storage.setAlarm(expires)
    return true
  }

  async lookup() {
    const pair = await this.ctx.storage.get('pair')
    return pair?.expires > Date.now() ? pair.device : null
  }

  async used(device) {
    if (await this.lookup() === device) await this.ctx.storage.deleteAll()
  }

  async alarm() {
    if (!await this.lookup()) await this.ctx.storage.deleteAll()
  }

  fetch(request) {
    const path = new URL(request.url).pathname
    if (path === '/connect') {
      for (const old of this.ctx.getWebSockets()) {
        this.disconnect(old)
        old.close(1000, 'Reconnected')
      }
      const [client, desktop] = Object.values(new WebSocketPair())
      this.ctx.acceptWebSocket(desktop)
      desktop.serializeAttachment({ device: request.headers.get('X-Sheet-Device'), codes: [] })
      return new Response(null, { status: 101, webSocket: client })
    }
    const socket = this.ctx.getWebSockets().find(ws => ws.readyState === 1)
    if (!socket) return reply(503)
    if (this.pending.size >= 128) return reply(429)
    const id = ++this.next >>> 0
    return new Promise(resolve => {
      const timeout = setTimeout(() => this.stop(id), 90000)
      this.pending.set(id, { socket, resolve, timeout })
      request.signal.addEventListener('abort', () => this.stop(id), { once: true })
      this.upload(socket, id, path, request).catch(() => this.stop(id))
    })
  }

  async upload(socket, id, path, request) {
    const read = name => request.headers.get(name) || ''
    socket.send(JSON.stringify({ id, path, method: request.method, auth: read('Authorization'), guest: read('X-Sheet-Guest'), image: read('X-Sheet-Image') }))
    let size = 0
    if (request.body) {
      for await (const chunk of request.body) {
        if (!this.pending.has(id)) return
        size += chunk.length
        if (size > maxUpload) return this.stop(id, 413)
        const frame = new Uint8Array(4 + chunk.length)
        new DataView(frame.buffer).setUint32(0, id)
        frame.set(chunk, 4)
        socket.send(frame)
      }
    }
    socket.send(JSON.stringify({ id, ready: true }))
  }

  async webSocketMessage(socket, data) {
    if (typeof data !== 'string') {
      if (data.byteLength < 4) return
      const id = new DataView(data).getUint32(0)
      const entry = this.pending.get(id)
      if (entry?.socket !== socket || !entry.stream) return
      if (entry.stream.desiredSize < -8 * 1024 * 1024) return this.stop(id)
      entry.stream.enqueue(new Uint8Array(data, 4))
      return
    }
    const msg = JSON.parse(data)
    if (/^[0-9a-f]{64}$/.test(msg.register)) {
      const { device, codes } = socket.deserializeAttachment()
      const recent = codes.filter(at => Date.now() - at < 60000)
      if (recent.length >= 20) return socket.close(1008, 'Too many codes')
      socket.serializeAttachment({ device, codes: [...recent, Date.now()] })
      const ok = await room(this.env, `code:${msg.register}`).register(device)
      socket.send(JSON.stringify(ok ? { registered: msg.register } : { conflict: true }))
      return
    }
    const entry = this.pending.get(msg.id)
    if (entry?.socket !== socket) return
    if (msg.done || msg.failed) {
      clearTimeout(entry.timeout)
      this.pending.delete(msg.id)
      if (!entry.stream) entry.resolve(reply(502))
      else if (msg.failed) entry.stream.error(new Error('Connection lost'))
      else entry.stream.close()
      return
    }
    if (entry.stream) return
    clearTimeout(entry.timeout)
    const headers = new Headers(privateHeaders)
    const mime = /^(text\/event-stream|image\/(png|gif|jpeg|webp|avif|svg\+xml)|application\/json)$/.test(msg.mime) ? msg.mime : 'application/octet-stream'
    headers.set('Content-Type', mime)
    if (msg.missing) headers.set('X-Sheet-Images', 'missing')
    if (msg.stale) headers.set('X-Sheet-Stale', '1')
    const status = Number.isInteger(msg.status) && msg.status >= 200 && msg.status <= 599 ? msg.status : 502
    if ([204, 205, 304].includes(status)) {
      this.pending.delete(msg.id)
      return entry.resolve(new Response(null, { status, headers }))
    }
    const body = new ReadableStream({
      start(controller) { entry.stream = controller },
      cancel: () => this.stop(msg.id),
    }, { highWaterMark: 65536, size: chunk => chunk.byteLength })
    entry.resolve(new Response(body, { status, headers }))
  }

  stop(id, status = 503) {
    const entry = this.pending.get(id)
    if (!entry) return
    this.pending.delete(id)
    clearTimeout(entry.timeout)
    if (!entry.stream) entry.resolve(reply(status))
    else entry.stream.error(new Error('Disconnected'))
    if (entry.socket.readyState === 1) entry.socket.send(JSON.stringify({ id, cancel: true }))
  }

  disconnect(socket) {
    for (const [id, entry] of this.pending) if (entry.socket === socket) this.stop(id)
  }

  webSocketClose(socket) { this.disconnect(socket) }
  webSocketError(socket) { this.disconnect(socket) }
}
