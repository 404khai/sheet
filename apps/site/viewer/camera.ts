export type Camera = { x: number; y: number; z: number }
export type Point = [number, number]

export function zoom(camera: Camera, factor: number, x: number, y: number): Camera {
  const z = Math.min(16, Math.max(0.001, camera.z * factor))
  return { x: x + (camera.x - x) * z / camera.z, y: y + (camera.y - y) * z / camera.z, z }
}

function pan(camera: Camera, dx: number, dy: number): Camera {
  return { ...camera, x: camera.x + dx, y: camera.y + dy }
}

export function wheelCamera(camera: Camera, event: WheelEvent, bounds: DOMRect): Camera {
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? bounds.height : 1
  const dx = event.deltaX * unit, dy = event.deltaY * unit
  if (event.ctrlKey || event.metaKey) {
    return zoom(camera, Math.exp(-dy * 0.01), event.clientX - bounds.left, event.clientY - bounds.top)
  }
  return event.shiftKey && !dx ? pan(camera, -dy, 0) : pan(camera, -dx, -dy)
}

// Pointer coordinates are relative to the stage. Follow the midpoint even
// when a pinch hits the zoom limit or both fingers move together.
export function drag(camera: Camera, from: Point, to: Point, other?: Point): Camera {
  const dx = to[0] - from[0], dy = to[1] - from[1]
  if (!other) return pan(camera, dx, dy)
  const before = Math.hypot(from[0] - other[0], from[1] - other[1])
  const after = Math.hypot(to[0] - other[0], to[1] - other[1])
  const factor = before < 1 || after < 1 ? 1 : after / before
  return pan(zoom(camera, factor, (from[0] + other[0]) / 2, (from[1] + other[1]) / 2), dx / 2, dy / 2)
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
