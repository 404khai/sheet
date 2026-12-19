import { Deferred, Effect, Fiber, Semaphore } from 'effect'

export type PageBitmap = {
  readonly width: number
  readonly height: number
  close(): void
}

export type PageRaw<M> = {
  meta: M
  blob: Blob
}

export type PageReady<M> = M & {
  image: PageBitmap
}

type Entry<M> = {
  meta: M
  blob: Blob
  bitmap?: PageBitmap
  bitmapBytes: number
  lastUsed: number
}

export type PageCacheOptions<M, E = unknown> = {
  fetchPage: (index: number, signal: AbortSignal, highPriority: boolean) => Promise<PageRaw<M>>
  decodeBlob: (blob: Blob) => Promise<PageBitmap>
  bitmapBudgetBytes?: number
  prefetchConcurrency?: number
  onVersion?: (meta: M) => boolean
  mapError?: (cause: unknown) => E
}

const DEFAULT_BITMAP_BUDGET = 256 * 1024 * 1024
const DEFAULT_CONCURRENCY = 3

function defaultBudget(): number {
  const mem = typeof navigator !== 'undefined' && 'deviceMemory' in navigator
    ? Number((navigator as { deviceMemory?: number }).deviceMemory)
    : undefined
  if (mem !== undefined && Number.isFinite(mem) && mem <= 4) return 128 * 1024 * 1024
  return DEFAULT_BITMAP_BUDGET
}

// Effect-TS powered two-tier client cache for a single design version:
// - Structured fiber set owns all prefetch & decode fibers; clear() interrupts everything cleanly.
// - Deferred singleflight deduplicates concurrent fetches & decodes per page index.
// - Semaphore bounds background prefetch concurrency while interactive clicks bypass it.
// - Tier 1: decoded ImageBitmaps bounded by GPU byte budget for 0ms synchronous page switches.
// - Tier 2: compressed WebP/PNG blobs + parsed metadata for every page in RAM.
export function createPageCache<M, E = unknown>(options: PageCacheOptions<M, E>) {
  const {
    fetchPage,
    decodeBlob,
    bitmapBudgetBytes = defaultBudget(),
    prefetchConcurrency = DEFAULT_CONCURRENCY,
    onVersion,
    mapError = (e: unknown) => e as E,
  } = options

  const prefetchSem = Semaphore.makeUnsafe(prefetchConcurrency)
  const fibers = new Set<Fiber.Fiber<unknown, unknown>>()
  const entries = new Map<number, Entry<M>>()
  const inflight = new Map<number, Deferred.Deferred<Entry<M> | undefined, E>>()
  const decoding = new Map<number, Deferred.Deferred<PageBitmap | undefined, E>>()
  const queue: number[] = []
  const queued = new Set<number>()
  let activePrefetchFibers = 0
  let totalBitmapBytes = 0
  let clock = 0
  let activeIndex = -1
  let disposed = false

  function forkTracked<A, Err>(effect: Effect.Effect<A, Err>) {
    const fiber = Effect.runFork(effect)
    fibers.add(fiber)
    fiber.addObserver(() => { fibers.delete(fiber) })
    return fiber
  }

  function evictBitmaps(protectedIndex: number) {
    while (totalBitmapBytes > bitmapBudgetBytes) {
      let victimKey: number | undefined
      let oldest = Infinity
      for (const [idx, entry] of entries) {
        if (!entry.bitmap || idx === activeIndex || idx === protectedIndex) continue
        if (entry.lastUsed < oldest) {
          oldest = entry.lastUsed
          victimKey = idx
        }
      }
      if (victimKey === undefined) break
      const victim = entries.get(victimKey)
      if (!victim?.bitmap) break
      victim.bitmap.close()
      victim.bitmap = undefined
      totalBitmapBytes = Math.max(0, totalBitmapBytes - victim.bitmapBytes)
      victim.bitmapBytes = 0
    }
  }

  function attachBitmap(index: number, entry: Entry<M>, bitmap: PageBitmap) {
    if (entry.bitmap) {
      entry.bitmap.close()
      totalBitmapBytes = Math.max(0, totalBitmapBytes - entry.bitmapBytes)
    }
    entry.bitmap = bitmap
    entry.bitmapBytes = bitmap.width * bitmap.height * 4
    entry.lastUsed = ++clock
    totalBitmapBytes += entry.bitmapBytes
    evictBitmaps(index)
  }

  function seed(index: number, meta: M, blob: Blob, bitmap: PageBitmap) {
    if (disposed) {
      bitmap.close()
      return
    }
    const existing = entries.get(index)
    if (existing?.bitmap) {
      existing.bitmap.close()
      totalBitmapBytes = Math.max(0, totalBitmapBytes - existing.bitmapBytes)
    }
    const entry: Entry<M> = { meta, blob, bitmapBytes: 0, lastUsed: ++clock }
    entries.set(index, entry)
    attachBitmap(index, entry, bitmap)
    activeIndex = index
  }

  function setActive(index: number) {
    activeIndex = index
    const entry = entries.get(index)
    if (entry) entry.lastUsed = ++clock
  }

  // O(1) synchronous fast path: zero async ticks, zero loader, instant 1-frame canvas paint.
  function getReady(index: number): PageReady<M> | undefined {
    const entry = entries.get(index)
    if (!entry?.bitmap) return undefined
    entry.lastUsed = ++clock
    activeIndex = index
    return { ...entry.meta, image: entry.bitmap }
  }

  function decodeEntryEffect(index: number, entry: Entry<M>): Effect.Effect<PageBitmap | undefined, E> {
    if (entry.bitmap) {
      entry.lastUsed = ++clock
      return Effect.succeed(entry.bitmap)
    }
    const existing = decoding.get(index)
    if (existing) return Deferred.await(existing)

    const deferred = Deferred.makeUnsafe<PageBitmap | undefined, E>()
    decoding.set(index, deferred)

    const run = Effect.tryPromise({
      try: () => {
        const promise = decodeBlob(entry.blob)
        // Guarantee late-resolving bitmaps close even if this fiber was interrupted.
        promise.then(bm => {
          if (disposed || entries.get(index) !== entry) bm.close()
        }, () => {})
        return promise
      },
      catch: mapError,
    }).pipe(
      Effect.map(bitmap => {
        if (disposed || entries.get(index) !== entry) {
          bitmap.close()
          return undefined
        }
        attachBitmap(index, entry, bitmap)
        return bitmap
      }),
      Effect.onExit(exit => Effect.sync(() => {
        decoding.delete(index)
        Deferred.doneUnsafe(deferred, exit)
      })),
    )

    forkTracked(run)
    return Deferred.await(deferred)
  }

  function fetchEntryEffect(index: number, highPriority: boolean): Effect.Effect<Entry<M> | undefined, E> {
    const cached = entries.get(index)
    if (cached) return Effect.succeed(cached)
    const existing = inflight.get(index)
    if (existing) return Deferred.await(existing)

    const deferred = Deferred.makeUnsafe<Entry<M> | undefined, E>()
    inflight.set(index, deferred)

    const run = Effect.tryPromise({
      try: (signal) => fetchPage(index, signal, highPriority),
      catch: mapError,
    }).pipe(
      Effect.map(raw => {
        if (disposed) return undefined
        if (onVersion && !onVersion(raw.meta)) return undefined
        const prev = entries.get(index)
        if (prev) return prev
        const entry: Entry<M> = {
          meta: raw.meta,
          blob: raw.blob,
          bitmapBytes: 0,
          lastUsed: ++clock,
        }
        entries.set(index, entry)
        return entry
      }),
      Effect.onExit(exit => Effect.sync(() => {
        inflight.delete(index)
        Deferred.doneUnsafe(deferred, exit)
      })),
    )

    forkTracked(run)
    return Deferred.await(deferred)
  }

  function removeFromQueue(index: number) {
    if (!queued.delete(index)) return
    const pos = queue.indexOf(index)
    if (pos >= 0) queue.splice(pos, 1)
  }

  function ensureReadyEffect(index: number): Effect.Effect<PageReady<M> | undefined, E> {
    return Effect.gen(function* () {
      const immediate = getReady(index)
      if (immediate) return immediate
      removeFromQueue(index)
      const entry = yield* fetchEntryEffect(index, true)
      if (!entry || disposed) return undefined
      const bitmap = yield* decodeEntryEffect(index, entry)
      if (!bitmap || disposed) return undefined
      activeIndex = index
      entry.lastUsed = ++clock
      return { ...entry.meta, image: bitmap }
    })
  }

  function ensureReady(index: number): Promise<PageReady<M> | undefined> {
    return Effect.runPromise(ensureReadyEffect(index))
  }

  function pump() {
    if (disposed) return
    while (activePrefetchFibers < prefetchConcurrency && queue.length > 0) {
      const next = queue.shift()!
      queued.delete(next)
      if (entries.has(next) || inflight.has(next)) continue
      activePrefetchFibers++
      const worker = prefetchSem.withPermit(
        Effect.gen(function* () {
          const entry = yield* fetchEntryEffect(next, false)
          if (!entry || disposed) return
          // Eagerly decode into Tier 1 while we have GPU budget headroom so switches are 0ms.
          if (totalBitmapBytes < bitmapBudgetBytes * 0.85) {
            yield* decodeEntryEffect(next, entry)
          }
        }).pipe(Effect.ignore),
      ).pipe(
        Effect.ensuring(Effect.sync(() => {
          activePrefetchFibers--
          pump()
        })),
      )
      forkTracked(worker)
    }
  }

  function prefetchAll(pageCount: number, around: number) {
    if (disposed || pageCount <= 1) return
    // Radiate outward from the active page so adjacent pages become instant first.
    for (let dist = 1; dist < pageCount; dist++) {
      for (const candidate of [around + dist, around - dist]) {
        if (candidate < 0 || candidate >= pageCount) continue
        if (entries.has(candidate) || inflight.has(candidate) || queued.has(candidate)) continue
        queued.add(candidate)
        queue.push(candidate)
      }
    }
    pump()
  }

  function prioritize(index: number) {
    if (disposed || index < 0) return
    const cached = entries.get(index)
    if (cached) {
      // Already in Tier 2: fork a background decode fiber on hover/focus so click is 0ms.
      if (!cached.bitmap) {
        forkTracked(Effect.ignore(decodeEntryEffect(index, cached)))
      }
      return
    }
    if (inflight.has(index)) return
    removeFromQueue(index)
    queued.add(index)
    queue.unshift(index)
    pump()
  }

  function clear() {
    if (disposed) return
    disposed = true
    queue.length = 0
    queued.clear()
    for (const fiber of fibers) {
      Effect.runFork(Fiber.interrupt(fiber))
    }
    fibers.clear()
    for (const entry of entries.values()) {
      entry.bitmap?.close()
      entry.bitmap = undefined
    }
    entries.clear()
    inflight.clear()
    decoding.clear()
    totalBitmapBytes = 0
  }

  return {
    seed,
    setActive,
    getReady,
    ensureReady,
    ensureReadyEffect,
    prefetchAll,
    prioritize,
    clear,
    get size() { return entries.size },
    get bitmapBytes() { return totalBitmapBytes },
  }
}
