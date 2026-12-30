// Run against the unbound production configuration in local Wrangler, never a live library.
import { expect, test } from 'bun:test'

const origin = 'http://127.0.0.1:8793'
const offline = test.skipIf(process.env.SHEET_TEST_OFFLINE !== '1')

offline('retired reads and upgrade attempts resolve to static assets', async () => {
  // The disabled Worker always sends 503. A plain 200 here is an asset, not a 101 upgrade or a live stream.
  for (const path of ['/connect', '/library', '/design/test/live', '/public/device/test/live']) {
    const headers = { Authorization: 'Bearer test' }
    if (path === '/connect') Object.assign(headers, {
      Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13',
      'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==',
    })
    const response = await fetch(origin + path, { headers, redirect: 'error' })
    expect(response.status).toBe(200)
    expect(response.headers.get('Content-Type')).toContain('text/plain')
    expect(response.headers.get('Cache-Control')).toContain('no-store')
    expect(await response.text()).toContain('offline')
  }
  for (const path of ['/', '/d/device/test']) {
    const page = await fetch(origin + path)
    const html = await page.text()
    expect(html).toContain('Web sharing is offline')
    expect(html).not.toContain('<script')
  }
})

offline('disabled relay never acknowledges writes or logout', async () => {
  for (const path of ['/design/test/edit', '/design/test/delete', '/designs', '/pair', '/logout']) {
    const response = await fetch(origin + path, { method: 'POST', body: '{}', redirect: 'error' })
    expect(response.status).toBe(503)
  }
})
