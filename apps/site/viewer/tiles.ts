import { Effect, Fiber } from 'effect'
import type { visibleTiles } from './camera'

type Area = ReturnType<typeof visibleTiles>
type Cell = { key: string; level: number; column: number; row: number; distance: number }
type Tile = Pick<Cell, 'level' | 'column' | 'row'> & { image: ImageBitmap }
type FetchTile = (key: string, signal: AbortSignal) => Promise<ImageBitmap | undefined>

// One Effect-TS fiber queue per page revision. Panning interrupts only off-screen
// tile fibers without restarting downloads that still cover the viewport.
export function tileCache(fetchTile: FetchTile, redraw: () => void, failed: () => void, concurrency = 2, maxCached = 96) {
  const images = new Map<string, Tile>()
  const active = new Map<string, { fiber: Fiber.Fiber<void, never>; controller: AbortController }>()
  let pending: Cell[] = []
  let limit = maxCached
  let disposed = false

  function launchNext() {
    while (!disposed && active.size < concurrency && pending.length > 0) {
      const next = pending.pop()
      if (!next) return
      const { key, level, column, row } = next
      if (images.has(key) || active.has(key)) continue
      const controller = new AbortController()
      const { signal } = controller

      const job = Effect.tryPromise({
        try: (fiberSignal) => {
          const combined = AbortSignal.any([signal, fiberSignal, AbortSignal.timeout(15000)])
          const promise = fetchTile(key, combined)
          // Guarantee late-resolving bitmaps close even after fiber interruption.
          promise.then(img => {
            if (disposed || signal.aborted) img?.close()
          }, () => {})
          return promise
        },
        catch: (e) => e,
      }).pipe(
        Effect.match({
          onFailure: () => {
            if (disposed || signal.aborted) return
            failed()
          },
          onSuccess: (image) => {
            if (disposed || signal.aborted) {
              image?.close()
              return
            }
            if (!image) {
              // Superseded revision.
              pending = []
              return
            }
            images.set(key, { level, column, row, image })
            while (images.size > limit) {
              const oldest = images.entries().next()
              if (oldest.done) break
              oldest.value[1].image.close()
              images.delete(oldest.value[0])
            }
            redraw()
          },
        }),
        Effect.ensuring(Effect.sync(() => {
          const entry = active.get(key)
          if (entry?.controller === controller) active.delete(key)
          launchNext()
        })),
      )

      const fiber = Effect.runFork(job)
      active.set(key, { fiber, controller })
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
    for (const [key, entry] of active) {
      if (!wanted.has(key)) {
        entry.controller.abort()
        Effect.runFork(Fiber.interrupt(entry.fiber))
        active.delete(key)
      }
    }
    launchNext()
  }

  function clear() {
    disposed = true
    show()
    for (const tile of images.values()) tile.image.close()
    images.clear()
  }

  return { images, show, clear }
}
