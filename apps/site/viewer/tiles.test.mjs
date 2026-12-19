import assert from 'node:assert/strict'
import { setImmediate } from 'node:timers/promises'
import test from 'node:test'
import { tileCache } from './tiles.ts'

const area = { level: 2, left: 0, right: 3, top: 0, bottom: 1 }

test('pan keeps overlapping downloads, reuses decoded tiles and limits concurrency', async () => {
  const jobs = []
  let draws = 0, closed = 0
  const cache = tileCache((key, signal) => {
    const { promise, resolve } = Promise.withResolvers()
    jobs.push({ key, signal, finish: () => resolve({ close: () => closed++ }) })
    return promise
  }, () => draws++, assert.fail)
  cache.show(area)
  assert.equal(jobs.length, 2)
  assert.equal(jobs[0].key, '2/1/0')
  cache.show({ ...area, left: 1, right: 4 })
  assert.equal(jobs[0].signal.aborted, false)
  for (const job of jobs) {
    job.finish()
    await setImmediate()
  }
  assert.equal(draws, 3)
  assert.equal(cache.images.size, 3)
  const count = jobs.length
  cache.show()
  cache.show({ ...area, left: 1, right: 4 })
  assert.equal(jobs.length, count)
  cache.clear()
  assert.equal(closed, count)
})

test('a late decode cannot repopulate a discarded page', async () => {
  const { promise, resolve } = Promise.withResolvers()
  const cache = tileCache(() => promise, assert.fail, assert.fail)
  cache.show({ ...area, right: 1 })
  cache.clear()
  let closed = false
  resolve({ close: () => { closed = true } })
  await setImmediate()
  assert.ok(closed)
  assert.equal(cache.images.size, 0)
})

test('a failed tile can be retried without refetching its neighbors', async () => {
  let attempts = 0, failures = 0
  const cache = tileCache(async () => {
    if (++attempts === 1) throw new Error('offline')
    return { close() {} }
  }, () => {}, () => failures++)
  cache.show(area)
  await setImmediate()
  assert.equal(failures, 1)
  cache.show(area)
  await setImmediate()
  assert.equal(attempts, 4)
  assert.equal(cache.images.size, 3)
  cache.clear()
})
