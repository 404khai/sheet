import type { visibleTiles } from './camera'

type Area = ReturnType<typeof visibleTiles>
type Cell = { key: string; level: number; column: number; row: number; distance: number }
type Tile = Pick<Cell, 'level' | 'column' | 'row'> & { image: ImageBitmap }
type FetchTile = (key: string, signal: AbortSignal) => Promise<ImageBitmap | undefined>

// One queue per page revision. Panning changes the queue without restarting
// downloads that still cover the viewport.
export function tileCache(fetchTile: FetchTile, redraw: () => void, failed: () => void, concurrency = 2, maxCached = 96) {
  const images = new Map<string, Tile>()
  const active = new Map<string, AbortController>()
  let pending: Cell[] = []
  let limit = maxCached

  async function worker() {
    while (pending.length) {
      const next = pending.pop()
      if (!next) return
      const { key, level, column, row } = next
      const controller = new AbortController()
      const { signal } = controller
      active.set(key, controller)
      try {
        const image = await fetchTile(key, AbortSignal.any([signal, AbortSignal.timeout(15000)]))
        if (signal.aborted) { image?.close(); return }
        if (!image) { pending = []; return } // Superseded revision.
        images.set(key, { level, column, row, image })
        while (images.size > limit) {
          const oldest = images.entries().next()
          if (oldest.done) break
          oldest.value[1].image.close()
          images.delete(oldest.value[0])
        }
        redraw()
      } catch {
        if (signal.aborted) return
        failed()
      } finally {
        if (!signal.aborted) active.delete(key)
      }
    }
  }

  function show(area?: Area) {
    pending = []
    const wanted = new Set<string>()
    if (area) {
      const { level, left, top, right, bottom } = area
      for (let row = top; row < bottom; row++) {
        for (let column = left; column < right; column++) {
          const key = [level, column, row].join('/')
          wanted.add(key)
          const hit = images.get(key)
          if (hit) {
            images.delete(key)
            images.set(key, hit)
          } else if (!active.has(key)) {
            const distance = Math.hypot(column + 0.5 - (right + left) / 2, row + 0.5 - (bottom + top) / 2)
            pending.push({ key, level, column, row, distance })
          }
        }
      }
      limit = Math.max(maxCached, wanted.size + 8)
      pending.sort((a, b) => b.distance - a.distance)
    }
    for (const [key, controller] of active) {
      if (!wanted.has(key)) {
        controller.abort()
        active.delete(key)
      }
    }
    // Leave server workers free for presence and saves.
    while (active.size < concurrency && pending.length) void worker()
  }

  function clear() {
    show()
    for (const tile of images.values()) tile.image.close()
    images.clear()
  }

  return { images, show, clear }
}
