import assert from 'node:assert/strict'
import test from 'node:test'
import { drag, needsDetail, rebase, shaderWindow, tileSize, visibleTiles, wheelCamera, zoom } from './camera.ts'

const bounds = { left: 200, top: 50, height: 600 }
const initial = { x: 50, y: -20, z: 2 }
const scroll = { deltaMode: 0, deltaX: -12, deltaY: 15, clientX: 490, clientY: 170 }

test('live content bounds keep a manually zoomed point at the same screen position', () => {
  const before = [40, -10, 440, 384], after = [-120, -100, 600, 474]
  const next = rebase(initial, before, after)
  assert.equal(next.z, initial.z)
  assert.equal(next.x + (100 - after[0]) * next.z, initial.x + (100 - before[0]) * initial.z)
  assert.equal(next.y + (200 - after[1]) * next.z, initial.y + (200 - before[1]) * initial.z)
  assert.deepEqual(rebase(next, after, before), initial)
})

test('two-finger scrolling pans both axes without zooming', () => {
  assert.deepEqual(wheelCamera(initial, scroll, bounds), { x: 62, y: -35, z: 2 })
  assert.deepEqual(wheelCamera(initial, { ...scroll, deltaY: 0 }, bounds), { x: 62, y: -20, z: 2 })
})

test('detail is based on the decoded pixels at the current display density', () => {
  assert.equal(needsDetail(440, 384, 2, 880, 768), false)
  assert.equal(needsDetail(440, 384, 1, 320, 280), true)
  assert.equal(needsDetail(8000, 300, 0.5, 4000, 149), true)
  assert.equal(needsDetail(440, 384, 2.5, 880, 768), true)
})

test('motion clips to the viewport, skips offscreen effects and bounds dense boards', () => {
  const surfaces = [[10, 0, 160, 86], [600, 0, 100, 100]]
  assert.deepEqual(shaderWindow(initial, 900, 600, surfaces), {
    left: 70, top: 0, width: 320, height: 152, camera: { x: -20, y: -20, z: 2 }, slots: [0],
  })
  assert.equal(shaderWindow(initial, 40, 40, surfaces), undefined)
  const many = Array.from({ length: 40 }, (_, i) => [0, 10, i + 1, 50])
  const window = shaderWindow(initial, 900, 600, many)
  assert.equal(window.slots.length, 24)
  assert.equal(window.slots.at(-1), 39)
  assert.equal(window.width, 80)
})

test('pinch and command-scroll keep the point under the cursor fixed', () => {
  for (const modifier of ['ctrlKey', 'metaKey']) {
    const next = wheelCamera(initial, { ...scroll, [modifier]: true }, bounds)
    assert.ok(next.z < initial.z)
    assert.ok(Math.abs(next.x + 120 * next.z - 290) < 1e-8)
    assert.ok(Math.abs(next.y + 70 * next.z - 120) < 1e-8)
  }
})

test('zoom stops at the size of the frame under the pointer across gestures', () => {
  const camera = { x: 0, y: 0, z: 1 }
  const view = { width: 1000, height: 900, layers: [['Card', [0, 0, 440, 384], 'hash'], ['Board', [520, 0, 1400, 960], 'hash']] }
  const limit = 900 / 384
  const capped = zoom(camera, 20, 240, 160, view)
  assert.equal(capped.z, limit)
  assert.equal(zoom(capped, 2, 240, 160, view), capped)
  assert.equal(zoom(camera, 4, 460, 150, view).z, limit)
  assert.equal(zoom(camera, 4, 560, 150, view).z, 1)
  assert.equal(drag(camera, [110, 20], [510, 20], [10, 20], view).z, limit)
  assert.equal(wheelCamera(camera, { ...scroll, deltaY: -200, metaKey: true }, bounds, view).z, limit)
  assert.equal(zoom(initial, 2, 1200, 200, view).z, 2, 'no reverse jump after panning')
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
