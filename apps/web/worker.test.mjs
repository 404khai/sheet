import { test, expect } from 'bun:test'

const origin = 'http://127.0.0.1:8790'
const digest = value => new Bun.CryptoHasher('sha256').update(value).digest('hex')
const key = () => Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString('base64url')

async function desktop(code) {
  const secret = key()
  const token = key()
  const device = digest(secret)
  const ws = new WebSocket(origin.replace('http:', 'ws:') + '/connect', { headers: { Authorization: `Bearer ${secret}` } })
  ws.binaryType = 'arraybuffer'
  const calls = []
  await new Promise((resolve, reject) => {
    ws.onopen = () => ws.send(JSON.stringify({ register: digest(code) }))
    ws.onerror = reject
    ws.onmessage = ({ data }) => {
      if (typeof data !== 'string') {
        const buffer = Buffer.from(data)
        const call = calls.find(call => call.id === buffer.readUInt32BE())
        call.body += buffer.subarray(4).toString()
        return
      }
      const msg = JSON.parse(data)
      if (msg.registered === digest(code)) return resolve()
      if (msg.path) return calls.push({ ...msg, body: '' })
      if (!msg.ready) return
      const call = calls.find(call => call.id === msg.id)
      const body = JSON.stringify(call.path === '/pair' ? { token } : { device, path: call.path })
      ws.send(JSON.stringify({ id: msg.id, status: 200, mime: 'application/json' }))
      const bytes = Buffer.alloc(4 + body.length)
      bytes.writeUInt32BE(msg.id)
      bytes.write(body, 4)
      ws.send(bytes)
      ws.send(JSON.stringify({ id: msg.id, done: true }))
    }
  })
  return { device, token, ws, calls }
}

test('two desktops, same design id: scoped bearer and isolated public routes', async () => {
  const code = () => Array.from(crypto.getRandomValues(new Uint8Array(8)), n => 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789'[n % 32]).join('')
  const a = code(), b = code()
  const first = await desktop(a)
  const second = await desktop(b)
  try {
    const pair = code => fetch(`${origin}/pair`, { method: 'POST', body: JSON.stringify({ code, name: 'Browser' }) })
    expect((await pair('0000-0000')).status).toBe(403)
    const response = await pair(b)
    expect(response.status).toBe(200)
    const { token } = await response.json()
    expect(token).toBe(`${second.device}.${second.token}`)
    expect((await pair(b)).status).toBe(403)
    const headers = { Authorization: `Bearer ${token}` }
    const library = await fetch(`${origin}/library`, { headers })
    expect((await library.json()).device).toBe(second.device)
    expect(second.calls[1].auth).toBe(`Bearer ${second.token}`)
    const link = `${origin}/public/${first.device}/design_test`
    const guest = await fetch(`${link}/live`, { headers })
    expect((await guest.json()).device).toBe(first.device)
    expect(first.calls[0].auth).toBe('')
    expect(first.calls[0].path).toBe('/public/design_test/live')
    expect((await fetch(`${link}/edit`, { method: 'POST', headers })).status).toBe(404)
    expect((await fetch(`${origin}/design/design_test/edit`, { method: 'POST' })).status).toBe(403)
    expect((await fetch(`${origin}/api/handoff/anything`, { headers })).status).toBe(404)
    expect((await fetch(`${origin}/design/design_test/visibility`, { method: 'POST', headers, body: 'true' })).status).toBe(200)
    expect(second.calls.at(-1).body).toBe('true')
    expect(first.calls.length).toBe(1)
  } finally {
    first.ws.close()
    second.ws.close()
  }
})
