import assert from 'node:assert/strict'
import { setImmediate } from 'node:timers/promises'
import test from 'node:test'
import { createPageCache } from './pages.ts'

function fakeBitmap(width = 100, height = 100) {
  let closed = false
  return {
    width,
    height,
    get closed() { return closed },
    close() { closed = true },
  }
}

test('first visits paint the selected crop while every detail request is stalled', () => {
  const image = fakeBitmap(2048, 2048)
  const pages = Array.from({ length: 64 }, (_, index) => ({
    index, crop: [index % 8 * 256, Math.floor(index / 8) * 256, 256, 256],
  }))
  const requests = []
  const cache = createPageCache({
    previews: { image, pages },
    fetchPage: (_, signal) => {
      requests.push(signal)
      return new Promise(() => {})
    },
    decodeBlob: assert.fail,
  })
  cache.prefetchAll(pages.length, 0)
  for (const index of [63, 1, 42, 0, 23]) {
    const page = cache.select(index)
    assert.equal(page.image, image)
    assert.equal(page.index, index)
    assert.deepEqual(page.crop, pages[index].crop)
  }
  assert.equal(requests.length, 2)
  cache.clear()
  assert.ok(requests.every(signal => signal.aborted))
  assert.ok(image.closed)
  assert.equal(cache.select(0), undefined)
})

test('detail eviction and a newer save never remove or overwrite the current preview', async () => {
  const image = fakeBitmap()
  const pages = [0, 1, 2].map(index => ({ index, version: 'a' }))
  const cache = createPageCache({
    previews: { image, pages },
    bitmapBudgetBytes: 400,
    fetchPage: async index => ({
      meta: { index, version: index === 2 ? 'b' : 'a' }, blob: new Blob(),
    }),
    decodeBlob: async () => fakeBitmap(10, 10),
    accept: (page, index) => page.index === index && page.version === 'a',
  })
  cache.select(0)
  const sharp = await cache.ensureReady(0)
  assert.equal(cache.select(0).image, sharp.image)
  cache.select(1)
  await cache.ensureReady(1)
  assert.ok(sharp.image.closed)
  assert.equal(cache.select(0).image, image)
  assert.equal(await cache.ensureReady(2), undefined)
  assert.equal(cache.select(2).image, image)
  assert.ok(!image.closed)
  cache.clear()
  assert.ok(image.closed)
})

test('cached pages switch synchronously with zero extra network calls', async () => {
  let fetches = 0
  let decodes = 0
  const cache = createPageCache({
    fetchPage: async (index) => {
      fetches++
      return { meta: { index, version: 'v1' }, blob: new Blob([String(index)]) }
    },
    decodeBlob: async () => {
      decodes++
      return fakeBitmap(10, 10)
    },
  })

  const first = fakeBitmap(10, 10)
  cache.seed(0, { index: 0, version: 'v1' }, new Blob(['0']), first)
  cache.prefetchAll(3, 0)
  await setImmediate()
  await setImmediate()

  assert.equal(fetches, 2)
  assert.equal(decodes, 2)
  const hit1 = cache.getReady(1)
  const hit2 = cache.getReady(2)
  const hit0 = cache.getReady(0)
  assert.equal(hit1?.index, 1)
  assert.equal(hit2?.index, 2)
  assert.equal(hit0?.index, 0)
  assert.equal(fetches, 2)
  cache.clear()
  assert.ok(first.closed)
})

test('prioritize jumps a hovered page to the front and deduplicates inflight clicks', async () => {
  const order = []
  const gates = new Map()
  const cache = createPageCache({
    prefetchConcurrency: 1,
    fetchPage: (index) => {
      order.push(index)
      const deferred = Promise.withResolvers()
      gates.set(index, deferred)
      return deferred.promise
    },
    decodeBlob: async () => fakeBitmap(10, 10),
  })

  cache.seed(0, { index: 0, version: 'v1' }, new Blob(['0']), fakeBitmap(10, 10))
  cache.prefetchAll(5, 0)
  // Concurrency 1 starts page 1 immediately; queue holds [2, 3, 4].
  assert.deepEqual(order, [1])
  cache.prioritize(4)
  // Finish page 1 -> next started must be prioritized page 4, not 2.
  gates.get(1).resolve({ meta: { index: 1, version: 'v1' }, blob: new Blob(['1']) })
  await setImmediate()
  await setImmediate()
  assert.deepEqual(order, [1, 4])

  // Clicking page 4 while inflight joins the exact same request instead of refetching.
  const readyPromise = cache.ensureReady(4)
  assert.deepEqual(order, [1, 4])
  gates.get(4).resolve({ meta: { index: 4, version: 'v1' }, blob: new Blob(['4']) })
  const ready = await readyPromise
  assert.equal(ready?.index, 4)
  assert.equal(order.filter(i => i === 4).length, 1)
  assert.deepEqual(order.slice(0, 2), [1, 4])
  cache.clear()
})

test('tier 1 evicts oldest bitmaps under budget while keeping tier 2 blobs for offline re-decode', async () => {
  let fetches = 0
  let decodes = 0
  const bitmaps = new Map()
  // Each 10x10 bitmap is 400 bytes; budget 800 bytes holds 2 bitmaps.
  const cache = createPageCache({
    bitmapBudgetBytes: 800,
    fetchPage: async (index) => {
      fetches++
      return { meta: { index, version: 'v1' }, blob: new Blob([String(index)]) }
    },
    decodeBlob: async (blob) => {
      decodes++
      const bm = fakeBitmap(10, 10)
      bitmaps.set(await blob.text(), bm)
      return bm
    },
  })

  const bm0 = fakeBitmap(10, 10)
  cache.seed(0, { index: 0, version: 'v1' }, new Blob(['0']), bm0)
  await cache.ensureReady(1)
  // Touch page 0 so page 1 is older, then load page 2 (active becomes 2).
  cache.getReady(0)
  await cache.ensureReady(2)

  // Page 1 bitmap was evicted, page 0 and page 2 remain decoded.
  assert.equal(cache.getReady(1), undefined)
  assert.ok(cache.getReady(2))
  assert.equal(fetches, 2)

  // Switching back to page 1 decodes from Tier 2 blob with ZERO network fetches.
  const back = await cache.ensureReady(1)
  assert.equal(back?.index, 1)
  assert.equal(fetches, 2)
  assert.equal(decodes, 3)
  cache.clear()
})
