import { expect, test } from 'bun:test'

const origin = 'http://127.0.0.1:8790'
const digest = value => new Bun.CryptoHasher('sha256').update(value).digest('hex')
const random = () => Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString('base64url')
const path = '/design/design_test'
const data = obj => `data: ${JSON.stringify(obj)}\n\n`
const rename = (name, id) => Buffer.from(JSON.stringify({ id, edit: { kind: 'rename', name }, files: [] }) + '\n')

function library() {
  const secret = random()
  const token = random()
  const device = digest(secret)
  const code = Array.from(crypto.getRandomValues(new Uint8Array(8)), n => 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789'[n % 32]).join('')
  const browser = { id: 'browser_1', hash: digest(token), expiresAt: Date.now() + 604800000, sync: true }
  const saved = []
  const kits = []
  const desktop = { gzip: false, wait: 0 }
  const headers = { Authorization: `Bearer ${device}.${token}`, 'X-Sheet-Sync': '1' }
  const get = (url, extra = {}) => fetch(origin + url, { headers: { ...headers, ...extra } })
  const post = (route, body) => fetch(origin + route, { method: 'POST', headers, body })
  const edit = body => post(path + '/edit', body)
  const pair = async () => {
    const response = await fetch(origin + '/pair', { method: 'POST', body: JSON.stringify({ code, name: 'Test' }) })
    expect(response.status).toBe(200)
    const result = await response.json()
    expect(result.sync).toBe(browser.sync)
    expect(result.expiresAt).toBe(browser.expiresAt)
    expect(result.token === `${device}.${token}`).toBeTrue()
  }
  async function connect(browsers = [browser], answer = () => 200, mirror = false) {
    const ws = new WebSocket(origin.replace('http:', 'ws:') + '/connect', { headers: { Authorization: `Bearer ${secret}` } })
    ws.binaryType = 'arraybuffer'
    const requests = new Map()
    const send = object => ws.send(JSON.stringify(object))
    const write = (id, body) => {
      const buffer = Buffer.alloc(4 + Buffer.byteLength(body))
      buffer.writeUInt32BE(id)
      buffer.set(Buffer.from(body), 4)
      ws.send(buffer)
    }
    await new Promise((resolve, reject) => {
      ws.onerror = () => reject(new Error('Test desktop could not connect'))
      ws.onopen = () => {
        send({ sync: 1, browsers, mirrorVersion: mirror ? 1 : undefined })
        send({ register: digest(code) })
      }
      ws.onmessage = ({ data: frame }) => {
        if (typeof frame !== 'string') {
          const bytes = Buffer.from(frame)
          requests.get(bytes.readUInt32BE()).body.push(bytes.subarray(4))
          return
        }
        const message = JSON.parse(frame)
        const { id } = message
        if (message.mirror) {
          send({ copy: '/library', data: { designs: [{ id: 'design_test', name: 'Never opened' }], public: [], accent: 'blue', language: 'ko' } })
          send({ copy: path + '/live', data: { document: { id: 'design_test', name: 'Never opened', nodes: {} }, turn: 19 } })
          write(0, JSON.stringify({ asset: 'hero', type: 'image/png' }) + '\nhero pixels')
          return
        }
        if (message.registered) return resolve()
        if (message.path) return requests.set(id, { ...message, body: [] })
        if (!message.ready) return
        const req = requests.get(id)
        requests.delete(id)
        if (req.replay) {
          saved.push({ ...req, body: Buffer.concat(req.body) })
          const status = answer(req)
          if (!status) {
            resolve()
            return ws.close()
          }
          send({ id, status, mime: 'application/json' })
        } else if (req.path === '/pair') {
          send({ id, status: 200, mime: 'application/json' })
          write(id, JSON.stringify({ token, browserId: browser.id, sync: browser.sync, expiresAt: browser.expiresAt }))
        } else if (req.path === '/library') {
          const body = data({ designs: [{ id: 'design_test', name: 'Draft' }], public: [], accent: 'blue', language: 'ja', kits })
          const gzip = desktop.gzip && req.gzip
          const answer = () => {
            if (desktop.fail) return send({ id, failed: true })
            if (desktop.status) {
              send({ id, status: desktop.status })
              return send({ id, done: true })
            }
            send({ id, status: 200, mime: 'text/event-stream', gzip })
            write(id, gzip ? Bun.gzipSync(body) : body)
            send({ id, done: true })
          }
          if (desktop.wait) setTimeout(answer, desktop.wait)
          else answer()
          return
        } else if (req.path === path + '/live') {
          send({ id, status: 200, mime: 'text/event-stream' })
          const text = data({ turn: 1, document: { id: 'design_test', name: 'Draft', nodes: { a: { id: 'a' } } }, guests: ['private'], git: {} })
          write(id, text.slice(0, 15))
          write(id, text.slice(15) + ':\n\n' + data({ turn: 2, change: { nodes: [{ id: 'b', text: 'é' }], gone: ['a'] } }))
        } else if (req.path === '/kit/acme') {
          send({ id, status: 200, mime: 'application/octet-stream' })
          write(id, 'packed kit')
        } else if (req.path === '/image') {
          send({ id, status: 200, mime: 'image/png' })
          write(id, 'test picture')
        } else {
          send({ id, status: 403 })
        }
        send({ id, done: true })
      }
    })
    return () => new Promise(resolve => {
      if (ws.readyState === WebSocket.CLOSED) return resolve()
      ws.onclose = resolve
      ws.close()
    })
  }
  async function prepare() {
    const down = await connect()
    await pair()
    await (await get('/library')).text()
    await (await get(path + '/live')).text()
    await (await get('/image', { 'X-Sheet-Image': 'asset_test' })).text()
    await down()
  }
  return { device, browser, pair, get, post, edit, connect, saved, kits, desktop, prepare }
}

async function snapshot(response) {
  expect(response.status).toBe(200)
  expect(response.headers.get('X-Sheet-Sync')).toBe('cloud')
  const reader = response.body.getReader()
  let text = ''
  try {
    while (!text.includes('\n\n')) {
      const { value, done } = await reader.read()
      if (done) throw Error('Missing snapshot')
      text += Buffer.from(value).toString()
    }
    return JSON.parse(text.split('\n\n')[0].slice(6))
  } finally { await reader.cancel() }
}

test('desktop closed: scoped snapshots, binary edits, ordered replay and clean return to live mode', async () => {
  const app = library()
  await app.prepare()
  const list = await snapshot(await app.get('/library'))
  expect(list.designs[0].name).toBe('Draft')
  expect(list.language).toBe('ja')
  expect(await (await app.get('/image', { 'X-Sheet-Image': 'asset_test' })).text()).toBe('test picture')
  expect((await app.get(path + '/live', { Authorization: `Bearer ${app.device}.${random()}` })).status).not.toBe(200)
  expect((await app.get(`/public/${app.device}/design_test/live`)).status).not.toBe(200)
  const first = rename('Offline', 'edit_first')
  const head = { id: 'edit_second', edit: { kind: 'addAsset', asset: { id: 'asset_new', name: 'Icon', mediaType: 'image/png' } }, files: [3] }
  const second = Buffer.concat([Buffer.from(JSON.stringify(head) + '\n'), Buffer.from([0, 1, 255])])
  for (const body of [first, first, second]) expect((await app.edit(body)).status).toBe(202)
  expect((await app.edit(rename('Different', 'edit_first'))).status).toBe(409)
  expect((await app.edit('malformed')).status).toBe(400)
  const state = await snapshot(await app.get(path + '/live'))
  expect(state.document.nodes).toEqual({ b: { id: 'b', text: 'é' } })
  expect(state.guests).toBeUndefined()
  expect(state.git).toBeUndefined()
  expect(state.cloudEdits).toEqual([first.toString('base64'), second.toString('base64')])
  const down = await app.connect()
  try {
    await Bun.sleep(100)
    expect(app.saved.map(s => s.body)).toEqual([first, second])
    expect(app.saved.every(s => !s.auth && s.replay.browserId === app.browser.id && s.replay.acceptedAt <= Date.now())).toBeTrue()
    const live = await app.get(path + '/live')
    expect(live.headers.has('X-Sheet-Sync')).toBeFalse()
    await live.text()
  } finally { await down() }
  expect((await snapshot(await app.get(path + '/live'))).cloudEdits).toEqual([])
})

test('compressed answers keep a readable cloud copy, which stands in for a slow desktop until it answers', async () => {
  const app = library()
  app.desktop.gzip = true
  const down = await app.connect()
  try {
    await app.pair()
    const packed = await app.get('/library')
    expect(packed.headers.get('Content-Encoding')).toBe('gzip')
    expect(await packed.text()).toContain('"name":"Draft"')
    await Bun.sleep(100)
    app.desktop.wait = 5000
    const copy = await app.get('/library')
    expect(copy.headers.get('X-Sheet-Sync')).toBe('cloud')
    // The copy ends once the desktop is back, so the browser asks again.
    expect(await copy.text()).toContain('"name":"Draft"')
    // It ends too when the desktop gives up on the request.
    app.desktop.fail = true
    const failed = await app.get('/library')
    expect(failed.headers.get('X-Sheet-Sync')).toBe('cloud')
    await failed.text()
    // A refusal that comes late still ends access to the copies.
    app.desktop.fail = false
    app.desktop.status = 403
    await (await app.get('/library')).text()
    app.desktop.wait = 0
    expect((await app.get('/library')).status).toBe(403)
  } finally { await down() }
  expect((await app.get('/library')).status).toBe(503)
}, 30000)

test('added kits stay with the desktop closed, until they are removed', async () => {
  const app = library()
  app.kits.push({ id: 'acme', at: 1 })
  const open = await app.connect()
  await app.pair()
  await (await app.get('/library')).text()
  expect(await (await app.get('/kit/acme')).text()).toBe('packed kit')
  await open()
  expect((await snapshot(await app.get('/library'))).kits).toEqual([{ id: 'acme', at: 1 }])
  expect(await (await app.get('/kit/acme')).text()).toBe('packed kit')
  for (const route of ['/kits', '/kit/acme/delete']) expect((await app.post(route)).status).toBe(503)
  app.kits.pop()
  const down = await app.connect()
  await (await app.get('/library')).text()
  await down()
  expect((await app.get('/kit/acme')).status).toBe(404)
})

test('a dropped acknowledgement retries the original id; a refusal is recoverable and blocks dependent writes', async () => {
  const app = library()
  await app.prepare()
  const first = rename('Keep', 'edit_retry')
  for (const body of [first, rename('Later', 'edit_later')]) expect((await app.edit(body)).status).toBe(202)
  const lost = await app.connect(undefined, () => null)
  await Bun.sleep(100)
  await lost()
  const close = await app.connect(undefined, () => 409)
  try {
    await Bun.sleep(100)
    expect(app.saved.map(s => s.body)).toEqual([first, first])
    const live = await app.get(path + '/live')
    expect(live.headers.get('X-Sheet-Conflict')).toBe('1')
    await live.text()
    const recovered = await (await app.get(path + '/recovery')).json()
    expect(recovered.edits.length).toBe(2)
  } finally { await close() }
})

test('a removed pairing cannot retrieve snapshots or replay pending edits', async () => {
  const app = library()
  await app.prepare()
  expect((await app.edit(rename('Not applied', 'edit_cancel'))).status).toBe(202)
  const down = await app.connect([])
  await down()
  expect(app.saved.length).toBe(0)
  expect((await app.get('/library')).status).not.toBe(200)
  expect((await app.get(path + '/recovery')).status).toBe(403)
})

test('a relay-only pairing cannot opt itself in through request headers', async () => {
  const app = library()
  app.browser.sync = false
  await app.prepare()
  expect((await app.get('/library')).status).toBe(503)
  expect((await app.edit(rename('No copy', 'edit_disabled'))).status).toBe(503)
  expect((await app.get(path + '/recovery')).status).toBe(403)
})

test('expiry ends browser access but not previously accepted writes', async () => {
  const app = library()
  app.browser.expiresAt = Date.now() + 1500
  await app.prepare()
  expect((await app.edit(rename('Before expiry', 'edit_valid'))).status).toBe(202)
  await Bun.sleep(app.browser.expiresAt - Date.now() + 80)
  expect((await app.get('/library')).status).not.toBe(200)
  expect((await app.edit(rename('Expired', 'edit_late'))).status).not.toBe(202)
  const close = await app.connect()
  await close()
  expect(app.saved.length).toBe(1)
})

test('the desktop mirrors unseen designs and their assets even without a browser stream', async () => {
  const app = library()
  const close = await app.connect(undefined, undefined, true)
  await close()
  const list = await snapshot(await app.get('/library'))
  expect(list.language).toBe('ko')
  expect((await snapshot(await app.get(path + '/live'))).document.name).toBe('Never opened')
  expect(await (await app.get('/image', { 'X-Sheet-Image': encodeURIComponent('/api/asset/hero') })).text()).toBe('hero pixels')
})

test('create, edit, share and delete work with the desktop closed and replay in order', async () => {
  const app = library()
  await app.prepare()
  const created = '/design/design_new'
  const make = JSON.stringify({ id: 'design_new', name: 'Created from web' })
  for (let i = 0; i < 2; i++) expect((await app.post('/designs', make)).status).toBe(202)
  expect((await snapshot(await app.get(created + '/live'))).document.name).toBe('Created from web')
  expect((await app.post(created + '/edit', rename('Updated', 'edit_rename'))).status).toBe(202)
  expect((await app.post(created + '/visibility', 'true')).status).toBe(202)
  const list = await snapshot(await app.get('/library'))
  expect(list.designs.find(d => d.id === 'design_new').name).toBe('Updated')
  expect(list.public).toEqual(['design_new'])
  expect((await app.post(path + '/delete', '')).status).toBe(202)
  expect((await app.get(path + '/live')).status).toBe(410)
  expect((await snapshot(await app.get('/library'))).designs.map(d => d.id)).toEqual(['design_new'])
  const close = await app.connect()
  await Bun.sleep(100)
  await close()
  expect(app.saved.map(s => s.path)).toEqual(['/designs', created + '/edit', created + '/visibility', path + '/delete'])
  expect(app.saved.map(s => s.replay.seq)).toEqual([1, 2, 3, 4])
})

test('an over-limit edit is not acknowledged or added to the journal', async () => {
  const app = library()
  await app.prepare()
  expect((await app.edit(Buffer.alloc(4 * 1024 * 1024 + 1))).status).toBe(507)
  expect((await snapshot(await app.get(path + '/live'))).cloudEdits).toEqual([])
})

test('cloud previews include unsent changes and invalid names never reach the journal', async () => {
  const app = library()
  await app.prepare()
  for (const name of [' ', 'a\nb', 'x'.repeat(201)]) {
    expect((await app.post('/designs', JSON.stringify({ id: 'design_invalid', name }))).status).toBe(400)
    expect((await app.edit(rename(name, 'edit_invalid'))).status).toBe(400)
  }
  const edit = rename('New title', 'edit_title')
  expect((await app.edit(edit)).status).toBe(202)
  const preview = await app.get(path + '/thumbnail')
  expect(preview.status).toBe(203)
  const state = await preview.json()
  expect(state.document.nodes.b.text).toBe('é')
  expect(state.cloudEdits).toEqual([edit.toString('base64')])
})
