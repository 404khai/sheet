import { DurableObject } from 'cloudflare:workers'
import { Sync, maxSnapshot } from './sync.mjs'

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
// The desktop pings every 15 seconds. One that has missed three is asleep or gone.
const silence = 45000
// How long a page waits for the desktop before it is shown the cloud copy.
const patience = 4000
const imageMime = /^image\/(png|gif|jpeg|webp|avif|svg\+xml)$/

function cacheKey(path, image) {
  if (path === '/image') {
    try {
      const asset = /^(?:asset:|\/api\/asset\/)([\w-]+)(?:[?#].*)?$/.exec(decodeURIComponent(image))
      if (asset) return `asset:${asset[1]}`
    } catch {}
  }
  return path === '/image' || path.endsWith('/picture') ? `${path}:${image}` : path
}

async function digest(value) {
  const data = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(value))
  return Array.from(new Uint8Array(data), n => n.toString(16).padStart(2, '0')).join('')
}

/** Feeds a compressed answer to `capture`, which stores plain text. */
function unpacked(capture) {
  const { readable, writable } = new DecompressionStream('gzip')
  const writer = writable.getWriter()
  const read = (async () => {
    for await (const chunk of readable) capture.push(chunk)
    capture.finish()
  })()
  // An answer cut short leaves the copy as it was.
  read.catch(() => {})
  return {
    push: bytes => { writer.write(bytes).catch(() => {}) },
    finish: () => { writer.close().catch(() => {}) },
  }
}

async function asset(env, url, file, type, gzip = false) {
  const source = await env.ASSETS.fetch(new URL(file, url))
  if (!source.ok) return reply(404)
  const headers = new Headers(privateHeaders)
  headers.set('Content-Type', type)
  headers.set('Content-Security-Policy', pagePolicy)
  // The page names the program by its build and a font by its version, so neither is ever asked for again.
  const kept = file.startsWith('/app.') || file.startsWith('/font/') ? url.searchParams.has('v') : false
  if (file !== '/index.html') headers.set('Cache-Control', `public, max-age=${kept ? '31536000, immutable' : '86400'}, no-transform`)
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
  const { token, expiresAt, sync } = await response.json()
  if (!/^[\w-]{43}$/.test(token)) return reply(502)
  await slot.used(device)
  const expires = Math.min(Date.now() + 7 * 86400000, Number.isSafeInteger(expiresAt) ? expiresAt : Infinity)
  return Response.json({ token: `${device}.${token}`, expiresAt: expires, sync: sync === true }, { headers: privateHeaders })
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
    if (get && path === '/font/allo-interface.ttf') return asset(env, url, `${path}.gz`, 'font/ttf', true)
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
    const allowed = get ? /^\/(library|image|kits|kit\/[\w-]{1,80}|design\/[\w-]{1,80}\/(live|picture|thumbnail|recovery))$/ :
      /^\/(designs|kits|kit\/[\w-]{1,80}\/delete|design\/[\w-]{1,80}\/(edit|export|delete|visibility))$/
    if (!allowed.test(path)) return reply(404)
    if (Number(request.headers.get('Content-Length')) > maxUpload) return reply(413)
    headers.set('Authorization', `Bearer ${owner[2]}`)
    if (request.headers.get('X-Sheet-Sync') === '1') headers.set('X-Sheet-Sync', '1')
    return room(env, owner[1]).fetch(url.origin + path, { method: request.method, headers, body: request.body })
  },
}

export class Relay extends DurableObject {
  pending = new Map()
  viewers = new Set()
  next = crypto.getRandomValues(new Uint32Array(1))[0]

  constructor(ctx, env) {
    super(ctx, env)
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'))
    if (ctx.storage.sql.exec("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sessions'").toArray().length) {
      this.sync = new Sync(ctx.storage)
    }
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
    if (this.sync) {
      this.sync.expire()
      await this.sync.schedule()
    } else if (!await this.lookup()) await this.ctx.storage.deleteAll()
  }

  async fetch(request) {
    const path = new URL(request.url).pathname
    if (path === '/connect') {
      for (const old of this.ctx.getWebSockets()) {
        this.disconnect(old)
        old.close(1000, 'Reconnected')
      }
      const [client, desktop] = Object.values(new WebSocketPair())
      this.ctx.acceptWebSocket(desktop)
      desktop.serializeAttachment({ device: request.headers.get('X-Sheet-Device'), codes: [], epoch: crypto.randomUUID(), ready: !this.sync, at: Date.now() })
      return new Response(null, { status: 101, webSocket: client })
    }
    const auth = request.headers.get('Authorization')
    const hash = this.sync && auth && request.headers.get('X-Sheet-Sync') === '1' ? await digest(auth.slice(7)) : null
    const session = hash && this.sync.session(hash)
    const design = path.split('/')[2]
    if (path.endsWith('/recovery')) {
      if (!session) return reply(403)
      return Response.json({ design, edits: this.sync.overlay(design, true) }, { headers: privateHeaders })
    }
    const socket = this.desktop()
    const key = cacheKey(path, request.headers.get('X-Sheet-Image') || '')
    if (!socket || this.replaying || (this.sync && !socket.deserializeAttachment().ready && (session || this.sync.next()))) {
      if (request.method === 'POST' && (!session || path.endsWith('/export') || path.startsWith('/kit'))) {
        if (request.body) for await (const _ of request.body) {}
        return reply(503)
      }
      if (!session) return reply(503)
      if (path === '/library' || path.endsWith('/live')) {
        if (design && this.sync.deleted(design)) return reply(410)
        return this.watch(path, hash, request.signal)
      }
      if (request.method === 'POST') {
        const limit = path.endsWith('/edit') ? maxSnapshot : 1024
        const chunks = []
        let length = 0
        if (request.body) {
          for await (const chunk of request.body) {
            length += chunk.length
            if (length <= limit) chunks.push(chunk)
          }
        }
        if (length > limit) return reply(507)
        if (this.desktop() && !this.replaying) return reply(503)
        const body = new Uint8Array(length)
        let pos = 0
        for (const chunk of chunks) { body.set(chunk, pos); pos += chunk.length }
        const action = path.split('/').at(-1)
        const status = this.sync.enqueue(this.sync.session(hash), action, design, body)
        if (status !== 202) return reply(status)
        await this.sync.schedule()
        this.refresh('/library')
        if (action === 'edit' || action === 'delete') this.refresh(`/design/${design}/live`)
        return Response.json({ queued: true }, { status, headers: privateHeaders })
      }
      if (request.method !== 'GET') return reply(503)
      if (path.endsWith('/thumbnail')) {
        const state = this.sync.state(`/design/${design}/live`)
        if (!state) return reply(204, null)
        if (state.cloudEdits.length || !this.sync.copy(key)) {
          return Response.json({ document: state.document, cloudEdits: state.cloudEdits }, { status: 203, headers: privateHeaders })
        }
      }
      const copy = this.sync.copy(key)
      if (!copy) return reply(404)
      return new Response(copy.bytes, { headers: { ...privateHeaders, 'Content-Type': copy.type } })
    }
    if (this.pending.size >= 128) return reply(429)
    const id = this.requestId()
    return new Promise(resolve => {
      const timeout = setTimeout(() => this.stop(id), 90000)
      const entry = { socket, resolve, timeout, path, key, hash: session && hash }
      this.pending.set(id, entry)
      if (session && (path === '/library' || path.endsWith('/live'))) setTimeout(() => this.standIn(id, path, hash, request.signal), patience)
      request.signal.addEventListener('abort', () => this.stop(id), { once: true })
      this.upload(socket, id, path, request).catch(() => this.stop(id))
    })
  }

  /** The desktop's connection. One that went quiet is closed, so pages get the cloud copy and
   *  the desktop connects again when it wakes. */
  desktop() {
    for (const socket of this.ctx.getWebSockets()) {
      if (socket.readyState !== 1) continue
      const heard = Math.max(+this.ctx.getWebSocketAutoResponseTimestamp(socket) || 0, socket.deserializeAttachment().at ?? 0)
      if (!heard || Date.now() - heard < silence) return socket
      this.disconnect(socket)
      socket.close(1001, 'No answer')
    }
  }

  /** Shows the cloud copy to a page the desktop has not answered, until it does. */
  standIn(id, path, hash, signal) {
    const entry = this.pending.get(id)
    if (!entry || entry.stream || entry.late || !this.sync?.session(hash) || !this.sync.state(path)) return
    const copy = this.watch(path, hash, signal, entry)
    if (!copy.ok) return
    entry.late = true
    entry.resolve(copy)
  }

  requestId() {
    this.next = (this.next + 1) >>> 0 || 1
    return this.next
  }

  watch(path, hash, signal, entry) {
    const data = this.sync.event(path)
    if (!data) return reply(503)
    if (this.viewers.size >= 64) return reply(429)
    const viewer = { path, hash }
    const end = () => {
      if (!this.viewers.delete(viewer)) return
      clearInterval(viewer.timer)
      signal.removeEventListener('abort', end)
      try { viewer.stream.close() } catch {}
    }
    viewer.end = end
    if (entry) entry.end = end
    const stream = new ReadableStream({
      start: controller => {
        viewer.stream = controller
        this.viewers.add(viewer)
        signal.addEventListener('abort', end, { once: true })
        controller.enqueue(data)
        viewer.timer = setInterval(() => {
          if (!this.sync.session(hash) || controller.desiredSize < -2) return end()
          controller.enqueue(new TextEncoder().encode(':\n\n'))
        }, 4000)
      },
      cancel: end,
    })
    return new Response(stream, { headers: { ...privateHeaders, 'Content-Type': 'text/event-stream', 'X-Sheet-Sync': 'cloud' } })
  }

  refresh(path) {
    let data
    for (const viewer of this.viewers) {
      if (!path || !this.sync.session(viewer.hash)) { viewer.end(); continue }
      if (viewer.path !== path) continue
      data ??= this.sync.event(path)
      if (!data || viewer.stream.desiredSize < 0) viewer.end()
      else viewer.stream.enqueue(data)
    }
  }

  drain(socket) {
    if (socket.readyState !== 1 || this.replaying != null) return
    const row = this.sync.next()
    if (!row) {
      const attachment = socket.deserializeAttachment()
      const until = this.sync.active()?.expires ?? 0
      if (attachment.supportsMirror && attachment.mirroring !== until) {
        socket.serializeAttachment({ ...attachment, mirroring: until })
        socket.send(JSON.stringify({ mirror: !!until }))
      }
      return this.refresh()
    }
    const id = this.requestId()
    this.replaying = { id, socket }
    const timeout = setTimeout(() => this.stop(id), 90000)
    this.pending.set(id, { socket, replay: row, timeout })
    try {
      const bytes = this.sync.read(`edit:${row.seq}`, row.size)
      const replay = { browserId: row.browser, acceptedAt: row.accepted, seq: row.seq }
      const path = row.action === 'designs' ? '/designs' : `/design/${row.design}/${row.action}`
      socket.send(JSON.stringify({ id, path, method: 'POST', auth: '', image: '', guest: '', replay }))
      for (let pos = 0; pos < bytes.length; pos += 65536) {
        const part = bytes.subarray(pos, pos + 65536)
        const frame = new Uint8Array(part.length + 4)
        new DataView(frame.buffer).setUint32(0, id)
        frame.set(part, 4)
        socket.send(frame)
      }
      socket.send(JSON.stringify({ id, ready: true }))
    } catch { this.stop(id) }
  }

  replayed(id, entry, status) {
    clearTimeout(entry.timeout)
    this.pending.delete(id)
    if (this.replaying?.id !== id) return
    this.replaying = null
    if (this.sync.complete(entry.replay, status)) this.drain(entry.socket)
    else if (entry.socket.readyState === 1) {
      this.replaying = { id, socket: entry.socket }
      setTimeout(() => {
        if (this.replaying?.id !== id) return
        this.replaying = null
        this.drain(entry.socket)
      }, 3000)
    }
  }

  async upload(socket, id, path, request) {
    const read = name => request.headers.get(name) || ''
    socket.send(JSON.stringify({ id, path, method: request.method, auth: read('Authorization'), guest: read('X-Sheet-Guest'), image: read('X-Sheet-Image'), gzip: path === '/library' || path.endsWith('/live') }))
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
    if (socket.readyState !== 1) return
    if (typeof data !== 'string') {
      if (data.byteLength < 4) return
      const id = new DataView(data).getUint32(0)
      if (!id) {
        const session = this.sync?.active()
        if (!session || this.replaying) return
        const bytes = new Uint8Array(data, 4)
        const end = bytes.indexOf(10)
        if (end < 1 || end > 1024) return
        const { asset, type } = JSON.parse(new TextDecoder().decode(bytes.subarray(0, end)))
        if (/^[\w-]{1,100}$/.test(asset) && imageMime.test(type)) {
          this.sync.store(`asset:${asset}`, type, bytes.subarray(end + 1), session, socket.deserializeAttachment().epoch)
        }
        return
      }
      const entry = this.pending.get(id)
      if (entry?.socket !== socket || !entry.stream) return
      if (entry.stream.desiredSize < -8 * 1024 * 1024) return this.stop(id)
      const bytes = new Uint8Array(data, 4)
      entry.stream.enqueue(bytes)
      entry.capture?.push(bytes)
      return
    }
    const msg = JSON.parse(data)
    if (msg.copy && (msg.copy === '/library' || /^\/design\/[\w-]{1,80}\/live$/.test(msg.copy))) {
      const session = this.sync?.active()
      if (!session || this.replaying) return
      if (msg.missing) this.sync.forget(msg.copy)
      else this.sync.remember(msg.copy, msg.data, session, socket.deserializeAttachment().epoch)
      return
    }
    if (msg.sync === 1 && Array.isArray(msg.browsers)) {
      socket.serializeAttachment({ ...socket.deserializeAttachment(), ready: true, supportsMirror: msg.mirrorVersion === 1 })
      if (!this.sync && msg.browsers.some(b => b.sync)) this.sync = new Sync(this.ctx.storage)
      if (this.sync) {
        this.sync.reconcile(msg.browsers)
        this.drain(socket)
        await this.sync.schedule()
      }
      if (msg.pendingRemoval && !msg.browsers.some(b => b.id === msg.pendingRemoval)) {
        socket.send(JSON.stringify({ removed: msg.pendingRemoval }))
      }
      return
    }
    if (/^[0-9a-f]{64}$/.test(msg.register)) {
      const attachment = socket.deserializeAttachment()
      const { device, codes } = attachment
      const recent = codes.filter(at => Date.now() - at < 60000)
      if (recent.length >= 20) return socket.close(1008, 'Too many codes')
      socket.serializeAttachment({ ...attachment, codes: [...recent, Date.now()] })
      const ok = await room(this.env, `code:${msg.register}`).register(device)
      socket.send(JSON.stringify(ok ? { registered: msg.register } : { conflict: true }))
      return
    }
    const entry = this.pending.get(msg.id)
    if (entry?.socket !== socket) return
    if (entry.replay) {
      if (msg.done || msg.failed) this.replayed(msg.id, entry, msg.failed ? 503 : entry.status)
      else if (Number.isInteger(msg.status)) entry.status = msg.status
      return
    }
    if (msg.done || msg.failed) {
      clearTimeout(entry.timeout)
      this.pending.delete(msg.id)
      entry.end?.()
      if (!entry.stream) entry.resolve(reply(502))
      else if (msg.failed) entry.stream.error(new Error('Connection lost'))
      else {
        entry.capture?.finish()
        entry.stream.close()
      }
      return
    }
    if (entry.stream) return
    if (entry.late) {
      // It answers after all, so the pages on the cloud copy come back to it.
      this.refused(entry, msg.status)
      this.stop(msg.id)
      return this.refresh()
    }
    clearTimeout(entry.timeout)
    const headers = new Headers(privateHeaders)
    const mime = /^(text\/event-stream|image\/(png|gif|jpeg|webp|avif|svg\+xml)|application\/json)$/.test(msg.mime) ? msg.mime : 'application/octet-stream'
    headers.set('Content-Type', mime)
    if (msg.missing) headers.set('X-Sheet-Images', 'missing')
    if (msg.stale) headers.set('X-Sheet-Stale', '1')
    const status = Number.isInteger(msg.status) && msg.status >= 200 && msg.status <= 599 ? msg.status : 502
    if (entry.hash && status === 200 && !msg.stale) {
      if (entry.path.endsWith('/live') && this.sync.hasConflict(entry.path.split('/')[2])) headers.set('X-Sheet-Conflict', '1')
      if (mime === 'text/event-stream' || mime.startsWith('image/') || /^\/kit\/[\w-]+$/.test(entry.path)) {
        const capture = this.sync.capture(entry.key, mime, entry.hash, socket.deserializeAttachment().epoch)
        entry.capture = msg.gzip ? unpacked(capture) : capture
      }
    }
    this.refused(entry, status)
    if ([204, 205, 304].includes(status)) {
      this.pending.delete(msg.id)
      return entry.resolve(new Response(null, { status, headers }))
    }
    const body = new ReadableStream({
      start(controller) { entry.stream = controller },
      cancel: () => this.stop(msg.id),
    }, { highWaterMark: 65536, size: chunk => chunk.byteLength })
    if (msg.gzip) headers.set('Content-Encoding', 'gzip')
    entry.resolve(new Response(body, { status, headers, encodeBody: msg.gzip ? 'manual' : 'automatic' }))
  }

  /** The desktop's word on who may read, and what is left to, holds for the cloud copies too. */
  refused(entry, status) {
    if (entry.hash && status === 403) this.sync.revoke(entry.hash)
    if (entry.hash && status === 410) this.sync.forget(entry.key)
  }

  stop(id, status = 503) {
    const entry = this.pending.get(id)
    if (!entry) return
    if (entry.replay) return this.replayed(id, entry, 503)
    this.pending.delete(id)
    clearTimeout(entry.timeout)
    entry.end?.()
    if (!entry.stream) entry.resolve(reply(status))
    else entry.stream.error(new Error('Disconnected'))
    if (entry.socket.readyState === 1) entry.socket.send(JSON.stringify({ id, cancel: true }))
  }

  disconnect(socket) {
    for (const [id, entry] of this.pending) if (entry.socket === socket) this.stop(id)
    if (this.replaying?.socket === socket) this.replaying = null
  }

  webSocketClose(socket) {
    this.disconnect(socket)
    socket.close(1000, 'Disconnected')
  }
  webSocketError(socket) { this.disconnect(socket) }
}
