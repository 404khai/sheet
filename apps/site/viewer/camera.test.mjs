import assert from 'node:assert/strict'
import test from 'node:test'
import { drag, tileSize, visibleTiles, wheelCamera } from './camera.ts'

const bounds = { left: 200, top: 50, height: 600 }
const initial = { x: 50, y: -20, z: 2 }
const scroll = { deltaMode: 0, deltaX: -12, deltaY: 15, clientX: 490, clientY: 170 }

test('two-finger scrolling pans both axes without zooming', () => {
  assert.deepEqual(wheelCamera(initial, scroll, bounds), { x: 62, y: -35, z: 2 })
  assert.deepEqual(wheelCamera(initial, { ...scroll, deltaY: 0 }, bounds), { x: 62, y: -20, z: 2 })
})

test('pinch and command-scroll keep the point under the cursor fixed', () => {
  for (const modifier of ['ctrlKey', 'metaKey']) {
    const next = wheelCamera(initial, { ...scroll, [modifier]: true }, bounds)
    assert.ok(next.z < initial.z)
    assert.ok(Math.abs(next.x + 120 * next.z - 290) < 1e-8)
    assert.ok(Math.abs(next.y + 70 * next.z - 120) < 1e-8)
  }
})

test('a touch pair can pan and pinch at the same time', () => {
  const first = drag(initial, [10, 10], [30, 30], [110, 10])
  const second = drag(first, [110, 10], [130, 30], [30, 30])
  assert.ok(Math.abs(second.x - 70) < 1e-8 && Math.abs(second.y) < 1e-8)
  assert.ok(Math.abs(second.z - 2) < 1e-8)
  const pinched = drag(initial, [110, 10], [210, 10], [10, 10])
  assert.deepEqual(pinched, { x: 90, y: -50, z: 4 })
})

test('viewport tiles cover the visible area at native density, including fractional zoom', () => {
  for (const z of [0.001, 0.1, 0.33, 0.76, 1, 1.5, 4, 16]) {
    for (const ratio of [1, 1.5, 2, 3, 4]) {
      const { level, left, top, right, bottom } = visibleTiles({ x: -400, y: -50, z }, 1024, 768, ratio, 50000, 30000)
      const resolution = 2 ** (level / 2)
      assert.ok(resolution >= z * ratio && resolution < z * ratio * Math.SQRT2 + 1e-9)
      const span = tileSize / resolution
      assert.equal(left, Math.floor(400 / z / span))
      assert.equal(top, Math.floor(50 / z / span))
      assert.equal(right, Math.ceil(Math.min(50000, 1424 / z) / span))
      assert.equal(bottom, Math.ceil(Math.min(30000, 818 / z) / span))
    }
  }
  const offscreen = visibleTiles({ x: 1400, y: 0, z: 1 }, 1200, 720, 2, 640, 480)
  assert.ok(offscreen.left >= offscreen.right)
})
