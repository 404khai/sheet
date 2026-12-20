import type { Rect } from './session'

export type Camera = { x: number; y: number; z: number }
export type Point = [number, number]
export type Viewport = { width: number; height: number; layers: [string, Rect, string][] }

// Page images are relative to the content bounds. A new layer to the left or
// above changes that origin without moving any of the existing artwork.
export function rebase(camera: Camera, before: Rect, after: Rect): Camera {
  return pan(camera, (after[0] - before[0]) * camera.z, (after[1] - before[1]) * camera.z)
}

// Only allocate and repaint the part of the viewport with moving artwork.
// On very dense boards, prioritize the largest visible effects.
export function shaderWindow({ x, y, z }: Camera, width: number, height: number, surfaces: Rect[]) {
  const visible = []
  for (let slot = 0; slot < surfaces.length; slot++) {
    const [l, t, w, h] = surfaces[slot]
    const left = Math.max(0, x + l * z), top = Math.max(0, y + t * z)
    const right = Math.min(width, x + (l + w) * z), bottom = Math.min(height, y + (t + h) * z)
    if (right - left < 2 || bottom - top < 2) continue
    visible.push({ slot, left, top, right, bottom, area: (right - left) * (bottom - top) })
  }
  if (!visible.length) return
  if (visible.length > 24) {
    visible.sort((a, b) => b.area - a.area)
    visible.length = 24
    visible.sort((a, b) => a.slot - b.slot)
  }
  const left = Math.floor(Math.min(...visible.map(r => r.left)))
  const top = Math.floor(Math.min(...visible.map(r => r.top)))
  return {
    left, top, width: Math.ceil(Math.max(...visible.map(r => r.right))) - left,
    height: Math.ceil(Math.max(...visible.map(r => r.bottom))) - top,
    camera: { x: x - left, y: y - top, z }, slots: visible.map(r => r.slot),
  }
}

// Match the editor: use the frame under the pointer, or the closest one
// when pinching in a gutter. A large frame still allows actual size.
function zoomLimit({ width, height, layers }: Viewport, px: number, py: number) {
  let nearest = Infinity, limit = 16
  for (let i = layers.length - 1; i >= 0; i--) {
    const [x, y, w, h] = layers[i][1]
    const dx = Math.max(x - px, px - x - w, 0), dy = Math.max(y - py, py - y - h, 0)
    const distance = dx * dx + dy * dy
    if (distance >= nearest) continue
    nearest = distance
    limit = Math.min(16, Math.max(1, width / w, height / h))
    if (distance === 0) break
  }
  return limit
}

export function zoom(camera: Camera, factor: number, x: number, y: number, view?: Viewport): Camera {
  let z = Math.min(16, Math.max(0.001, camera.z * factor))
  if (view && z > 1 && z > camera.z) {
    const limit = zoomLimit(view, (x - camera.x) / camera.z, (y - camera.y) / camera.z)
    z = Math.min(z, Math.max(limit, camera.z))
  }
  if (z === camera.z) return camera
  return { x: x + (camera.x - x) * z / camera.z, y: y + (camera.y - y) * z / camera.z, z }
}

function pan(camera: Camera, dx: number, dy: number): Camera {
  return { ...camera, x: camera.x + dx, y: camera.y + dy }
}

export function wheelCamera(camera: Camera, event: WheelEvent, bounds: DOMRect, view?: Viewport): Camera {
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? bounds.height : 1
  const dx = event.deltaX * unit, dy = event.deltaY * unit
  if (event.ctrlKey || event.metaKey) {
    return zoom(camera, Math.exp(-dy * 0.01), event.clientX - bounds.left, event.clientY - bounds.top, view)
  }
  return event.shiftKey && !dx ? pan(camera, -dy, 0) : pan(camera, -dx, -dy)
}

// Pointer coordinates are relative to the stage. Follow the midpoint even
// when a pinch hits the zoom limit or both fingers move together.
export function drag(camera: Camera, from: Point, to: Point, other?: Point, view?: Viewport): Camera {
  const dx = to[0] - from[0], dy = to[1] - from[1]
  if (!other) return pan(camera, dx, dy)
  const before = Math.hypot(from[0] - other[0], from[1] - other[1])
  const after = Math.hypot(to[0] - other[0], to[1] - other[1])
  const factor = before < 1 || after < 1 ? 1 : after / before
  return pan(zoom(camera, factor, (from[0] + other[0]) / 2, (from[1] + other[1]) / 2, view), dx / 2, dy / 2)
}

export function needsDetail(width: number, height: number, scale: number, sourceWidth: number, sourceHeight: number) {
  return Math.round(width * scale) > sourceWidth || Math.round(height * scale) > sourceHeight
}

// Match PagePreview::tile. Round up to the next level so a tile never has
// fewer source pixels than the display pixels it covers.
export const tileSize = 1024
export function visibleTiles(camera: Camera, width: number, height: number, ratio: number, w: number, h: number) {
  const level = Math.min(12, Math.max(-20, Math.ceil(2 * Math.log2(camera.z * ratio))))
  const span = tileSize / 2 ** (level / 2)
  const { x, y, z } = camera
  return {
    level,
    left: Math.floor(Math.max(0, -x / z) / span),
    top: Math.floor(Math.max(0, -y / z) / span),
    right: Math.ceil(Math.min(w, (width - x) / z) / span),
    bottom: Math.ceil(Math.min(h, (height - y) / z) / span),
  }
}
