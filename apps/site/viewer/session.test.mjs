import assert from 'node:assert/strict'
import test from 'node:test'

// Run the real session loop against a controllable viewer transport. Each
// pending heartbeat stands in for one authenticated long poll in Sheet.
test('live saves refresh only the chosen page and a late render never changes the selection', async t => {
  globalThis.location = { hash: '#' + 'A'.repeat(43), pathname: '/design/demo' }
  globalThis.window = new EventTarget()
  globalThis.document = { title: '' }
  globalThis.createImageBitmap = async () => ({ width: 880, height: 768, close() { this.closed = true } })
  const pages = ['One', 'Two', 'Three']
  const presence = version => Response.json({ guests: [{ name: 'Quiet Fox', color: 1 }], you: 'Quiet Fox', accent: 'teal', version })
  const snapshot = (index, version, names = pages) => new Response(JSON.stringify({
    version, name: 'Test', branch: 'Main', pages: names, index, mime: 'image/png',
    region: [0, 0, 440, 384], layers: [['Frame ' + version, [0, 0, 440, 384], 'hash']],
  }) + '\nimage')
  const waits = [], images = []
  const stalled = Promise.withResolvers()
  let version = '1'
  t.mock.method(globalThis, 'fetch', async (path, { headers, signal }) => {
    assert.equal(headers.get('Authorization'), 'Bearer ' + 'A'.repeat(43))
    const action = path.slice(location.pathname.length)
    if (action === '/session') {
      assert.match(headers.get('X-Sheet-Guest'), /^[a-f0-9]{32}$/)
      const seen = headers.get('X-Sheet-Version')
      if (!seen) return presence(version)
      const next = Promise.withResolvers()
      waits.push({ seen, signal, reply: next.resolve })
      return next.promise
    }
    images.push(action)
    if (action === '/fast') return snapshot(1, version)
    const index = Number(action.split('/').at(-1))
    if (version === '3' && index === 2) return stalled.promise
    if (version === '5') return snapshot(0, version, ['One'])
    return snapshot(index, version)
  })

  const { connectViewer } = await import('./session.ts')
  let view = { kind: 'loading', slow: false }
  const session = connectViewer(update => {
    const previous = view
    view = typeof update === 'function' ? update(previous) : update
    if (view.cache !== previous.cache) previous.cache?.clear()
  })
  t.after(() => { session.stop(); view.cache?.clear() })
  const waitFor = condition => t.waitFor(() => assert.ok(condition()), { timeout: 2400, interval: 10 })
  await waitFor(() => waits.length === 1)
  assert.equal(waits[0].seen, '1')
  assert.equal(view.index, 1)
  assert.equal(images[0], '/fast')
  session.choose(2)
  await waitFor(() => view.index === 2)
  const old = view.page.image
  images.length = 0
  waits[0].reply(presence(version = '2'))
  await waitFor(() => waits.length === 2)
  assert.deepEqual(images, ['/fast/2'])
  assert.equal(old.closed, true)
  assert.equal(view.page.layers[0][0], 'Frame 2')
  assert.equal(view.info.accent, 'teal')
  assert.equal(view.info.you, 'Quiet Fox')
  waits[1].reply(presence(version = '3'))
  await waitFor(() => images.length === 2)
  session.choose(0)
  version = '4'
  stalled.resolve(snapshot(2, '3'))
  await waitFor(() => waits.length === 3)
  assert.equal(view.page.version, '2')
  assert.equal(waits[2].seen, '2')
  waits[2].reply(presence(version))
  await waitFor(() => waits.length === 4)
  assert.equal(view.index, 0)
  assert.equal(view.page.version, '4')
  session.choose(2)
  await waitFor(() => view.index === 2)
  waits[3].reply(presence(version = '5'))
  await waitFor(() => waits.length === 5)
  assert.equal(view.index, 0, 'deleting the active page uses the server fallback')
  assert.deepEqual(view.info.pages, ['One'])
  waits[4].reply(new Response(null, { status: 403 }))
  await waitFor(() => view.kind === 'error')
  assert.match(view.message, /no longer active/)
  assert.equal(document.title, 'Shared design · Sheet')
})
