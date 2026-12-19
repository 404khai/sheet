import { Data, Duration, Effect, Fiber } from 'effect'
import { useEffect, useRef, useState } from 'react'
import { createPageCache, type PageBitmap, type PageRaw } from './pages'

export type Guest = { name: string; color: number }
export type Rect = [number, number, number, number]
const glyphs = ['hash', 'type', 'shapes', 'image', 'link', 'toggle-left', 'component', 'viewfinder'] as const
type Glyph = typeof glyphs[number]
export type Page = { region: Rect; layers: [string, Rect, Glyph][]; version: string; image: PageBitmap }
type Metadata = Omit<Page, 'image'> & { name: string; branch: string; pages: string[]; index: number; mime: 'image/png' | 'image/webp' }
type Presence = { guests: Guest[]; you: string; version: string }
type Session = Pick<Metadata, 'name' | 'branch' | 'pages'> & Pick<Presence, 'guests' | 'you'>

class ViewerFatalError extends Data.TaggedError('ViewerFatalError')<{ readonly message: string }> {}
class NetworkError extends Data.TaggedError('NetworkError')<{ readonly cause?: unknown }> {}
type SessionError = ViewerFatalError | NetworkError

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function presence(value: unknown): value is Presence {
  return record(value) && typeof value.version === 'string' && typeof value.you === 'string'
    && Array.isArray(value.guests) && value.guests.every((g: unknown) =>
      record(g) && typeof g.name === 'string' && Number.isInteger(g.color))
}

function rect(value: unknown): value is Rect {
  return Array.isArray(value) && value.length === 4 && value.every(Number.isFinite) && value[2] > 0 && value[3] > 0
}

function snapshot(value: unknown): value is Metadata {
  return record(value) && typeof value.name === 'string' && typeof value.branch === 'string'
    && typeof value.version === 'string' && Array.isArray(value.pages)
    && value.pages.every((p: unknown) => typeof p === 'string')
    && typeof value.index === 'number' && Number.isSafeInteger(value.index) && value.index >= 0 && value.index < value.pages.length
    && (value.mime === 'image/png' || value.mime === 'image/webp') && rect(value.region)
    && Array.isArray(value.layers) && value.layers.every((l: unknown) =>
      Array.isArray(l) && typeof l[0] === 'string' && rect(l[1]) && glyphs.some(name => name === l[2]))
}

const token = location.hash.slice(1)
const guest = crypto.randomUUID().replaceAll('-', '')
const validUrl = /^[\w-]{43}$/.test(token) && /^\/design\/[\w-]+$/.test(location.pathname)
window.addEventListener('hashchange', () => location.reload())

export type Ready = { kind: 'ready'; info: Session; index: number; page: Page; status: 'switching' | 'reconnecting' | 'connected' }
type View =
  | { kind: 'loading'; slow: boolean }
  | { kind: 'error'; message: string }
  | Ready

function requestEffect(path: string, timeoutMs: number, version?: string, highPriority = false): Effect.Effect<Response, SessionError> {
  return Effect.tryPromise({
    try: async (signal) => {
      const headers = new Headers({ Authorization: 'Bearer ' + token })
      if (version !== undefined) headers.set('X-Sheet-Version', version)
      if (path === '/session') headers.set('X-Sheet-Guest', guest)
      const init: RequestInit & { priority?: 'high' | 'low' | 'auto' } = {
        headers,
        cache: 'no-store',
        redirect: 'error',
        signal,
        priority: highPriority ? 'high' : 'auto',
      }
      return fetch(location.pathname + path, init)
    },
    catch: (cause): SessionError => new NetworkError({ cause }),
  }).pipe(
    Effect.flatMap((response): Effect.Effect<Response, SessionError> => {
      if (response.status === 403 || response.status === 410) {
        return Effect.fail(new ViewerFatalError({ message: 'This link is no longer active. Ask the owner for a new one.' }))
      }
      if (response.status === 429) {
        return Effect.fail(new ViewerFatalError({ message: 'This design has reached its guest limit. Try again in a moment.' }))
      }
      if (response.status === 503) {
        return Effect.fail(new ViewerFatalError({ message: 'Sheet could not render this page. Ask the owner to check the design.' }))
      }
      if (!response.ok && !(version !== undefined && response.status === 409)) {
        return Effect.fail(new NetworkError({}))
      }
      return Effect.succeed(response)
    }),
    Effect.timeoutOrElse({
      duration: Duration.millis(timeoutMs),
      orElse: (): Effect.Effect<Response, SessionError> => Effect.fail(new NetworkError({})),
    }),
  )
}

export async function loadTile(path: string, version: string, signal: AbortSignal) {
  const fiber = Effect.runFork(
    requestEffect('/tile/' + path, 15000, version).pipe(
      Effect.flatMap((response) => {
        // The next heartbeat will fetch the new overview and invalidate the tile grid.
        if (response.status === 409) return Effect.succeed(undefined)
        return Effect.tryPromise({
          try: async () => createImageBitmap(await response.blob()),
          catch: (cause): SessionError => new NetworkError({ cause }),
        })
      }),
    ),
  )
  const onAbort = () => { Effect.runFork(Fiber.interrupt(fiber)) }
  signal.addEventListener('abort', onAbort, { once: true })
  try {
    return await Effect.runPromise(Fiber.join(fiber))
  } finally {
    signal.removeEventListener('abort', onAbort)
  }
}

function loadPageRawEffect(path: string, highPriority = false): Effect.Effect<PageRaw<Metadata>, SessionError> {
  return Effect.gen(function* () {
    const response = yield* requestEffect(path, 30000, undefined, highPriority)
    const buffer = yield* Effect.tryPromise({
      try: () => response.arrayBuffer(),
      catch: (cause): SessionError => new NetworkError({ cause }),
    })
    const bytes = new Uint8Array(buffer)
    const split = bytes.indexOf(10)
    if (split < 0) {
      return yield* Effect.fail(new ViewerFatalError({ message: 'The page download was incomplete. Try opening the link again.' }))
    }
    const data: unknown = yield* Effect.try({
      try: () => JSON.parse(new TextDecoder().decode(bytes.subarray(0, split))),
      catch: (): SessionError => new ViewerFatalError({ message: 'Sheet returned an incomplete page. Ask the owner to reopen the design.' }),
    })
    if (!snapshot(data)) {
      return yield* Effect.fail(new ViewerFatalError({ message: 'Sheet returned an incomplete page. Ask the owner to reopen the design.' }))
    }
    const blob = new Blob([bytes.subarray(split + 1)], { type: data.mime })
    return { meta: data, blob }
  })
}

// Start fetching the initial page in an Effect fiber immediately while React mounts.
let initialFiber: Fiber.Fiber<PageRaw<Metadata>, SessionError> | undefined
if (validUrl) {
  initialFiber = Effect.runFork(loadPageRawEffect('/page', true))
}

export function useViewer() {
  const [view, setView] = useState<View>({ kind: 'loading', slow: false })
  const actionsRef = useRef<{
    choose: (index: number) => void
    prefetch: (index: number) => void
  }>({ choose: () => {}, prefetch: () => {} })

  useEffect(() => {
    if (!validUrl) {
      setView({ kind: 'error', message: 'Ask the owner for the complete link, including everything after #.' })
      return
    }

    const fibers = new Set<Fiber.Fiber<unknown, unknown>>()
    let activeIndex = 0
    let currentVersion = ''
    let refreshingVersion = false
    let closed = false
    let guests: Guest[] = []
    let you = ''
    let pageCache: ReturnType<typeof createPageCache<Metadata, SessionError>> | undefined
    let activeSwitchFiber: Fiber.Fiber<void, never> | undefined
    const retiring: ReturnType<typeof createPageCache<Metadata, SessionError>>[] = []

    const forkTracked = <A, Err>(effect: Effect.Effect<A, Err>) => {
      const fiber = Effect.runFork(effect)
      fibers.add(fiber)
      fiber.addObserver(() => { fibers.delete(fiber) })
      return fiber
    }

    const stopAllFibers = () => {
      for (const fiber of fibers) Effect.runFork(Fiber.interrupt(fiber))
      fibers.clear()
    }

    const fail = (message: string) => {
      if (closed) return
      closed = true
      stopAllFibers()
      document.title = 'Shared design · Sheet'
      setView({ kind: 'error', message })
    }

    const makeCache = (version: string) => createPageCache<Metadata, SessionError>({
      fetchPage: (index, signal, highPriority) => {
        const fiber = Effect.runFork(loadPageRawEffect('/page/' + index, highPriority))
        const onAbort = () => { Effect.runFork(Fiber.interrupt(fiber)) }
        signal.addEventListener('abort', onAbort, { once: true })
        return Effect.runPromise(Fiber.join(fiber)).finally(() => signal.removeEventListener('abort', onAbort))
      },
      decodeBlob: blob => createImageBitmap(blob),
      onVersion: meta => meta.version === version,
      mapError: (e): SessionError => e instanceof ViewerFatalError ? e : new NetworkError({ cause: e }),
    })

    const retireCache = (old?: ReturnType<typeof createPageCache<Metadata, SessionError>>) => {
      if (!old) return
      retiring.push(old)
      // Wait one animation frame so React and Canvas finish swapping to the new bitmap before closing old ones.
      requestAnimationFrame(() => {
        const idx = retiring.indexOf(old)
        if (idx >= 0) retiring.splice(idx, 1)
        old.clear()
      })
    }

    const applyPage = (page: Metadata & { image: PageBitmap }, status: Ready['status'] = 'connected') => {
      activeIndex = page.index
      document.title = page.name + ' · Sheet'
      const { name, branch, pages, index } = page
      setView({ kind: 'ready', info: { name, branch, pages, guests, you }, index, page, status })
    }

    // Tracked slow-load hint and 30s initial deadline fibers.
    const slowFiber = forkTracked(
      Effect.sleep(Duration.millis(3500)).pipe(
        Effect.tap(() => Effect.sync(() => {
          setView(v => v.kind === 'loading' ? { kind: 'loading', slow: true } : v)
        })),
      ),
    )
    const deadlineFiber = forkTracked(
      Effect.sleep(Duration.seconds(30)).pipe(
        Effect.tap(() => Effect.sync(() => {
          fail('The design took too long to load. Check your connection and ask the owner to keep Sheet open.')
        })),
      ),
    )

    const loadVersionEffect = (path: string, reuseInitial: boolean): Effect.Effect<void, SessionError> =>
      Effect.gen(function* () {
        let raw: PageRaw<Metadata>
        if (reuseInitial && initialFiber) {
          const fiber = initialFiber
          initialFiber = undefined
          raw = yield* Fiber.join(fiber)
        } else {
          raw = yield* loadPageRawEffect(path, true)
        }
        const image = yield* Effect.tryPromise({
          try: () => createImageBitmap(raw.blob),
          catch: (cause): SessionError => new NetworkError({ cause }),
        })
        if (closed) {
          image.close()
          return
        }
        yield* Fiber.interrupt(slowFiber)
        yield* Fiber.interrupt(deadlineFiber)
        const nextCache = makeCache(raw.meta.version)
        nextCache.seed(raw.meta.index, raw.meta, raw.blob, image)
        const previous = pageCache
        pageCache = nextCache
        currentVersion = raw.meta.version
        applyPage({ ...raw.meta, image }, 'connected')
        retireCache(previous)
        // Immediately warm every other page into RAM + decoded ImageBitmap cache via Effect fibers.
        nextCache.prefetchAll(raw.meta.pages.length, raw.meta.index)
      })

    actionsRef.current = {
      prefetch(index: number) {
        pageCache?.prioritize(index)
      },
      choose(index: number) {
        const cache = pageCache
        if (!cache || index < 0 || closed) return
        if (index === activeIndex && !activeSwitchFiber) return

        // Cancel any previous in-flight page switch fiber immediately.
        if (activeSwitchFiber) {
          Effect.runFork(Fiber.interrupt(activeSwitchFiber))
          activeSwitchFiber = undefined
        }

        // Fast path: already decoded in Tier 1 -> synchronous 0ms switch, zero loader!
        const hit = cache.getReady(index)
        if (hit) {
          applyPage(hit, 'connected')
          cache.prefetchAll(hit.pages.length, index)
          return
        }

        // Slow path: decode from Tier 2 RAM blob (~15ms) or join/prioritize fetch fiber.
        // Only reveal the subtle switching pill if it genuinely takes >180ms.
        const switchProgram: Effect.Effect<void, never> = Effect.gen(function* () {
          const pillFiber = yield* Effect.forkChild(
            Effect.sleep(Duration.millis(180)).pipe(
              Effect.tap(() => Effect.sync(() => {
                setView(v => v.kind === 'ready' ? { ...v, status: 'switching' } : v)
              })),
            ),
          )
          yield* cache.ensureReadyEffect(index).pipe(
            Effect.tap((ready) => Effect.sync(() => {
              if (closed) return
              if (!ready) {
                // A version rollover arrived while fetching this page; re-request on latest cache.
                if (pageCache && pageCache !== cache) actionsRef.current.choose(index)
                return
              }
              applyPage(ready, 'connected')
              cache.prefetchAll(ready.pages.length, index)
            })),
            Effect.catch((error: SessionError) => Effect.sync(() => {
              if (closed) return
              if (error instanceof ViewerFatalError) fail(error.message)
              else setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
            })),
            Effect.ensuring(Fiber.interrupt(pillFiber)),
          )
        }).pipe(
          Effect.ensuring(Effect.sync(() => {
            activeSwitchFiber = undefined
          })),
        )

        activeSwitchFiber = forkTracked(switchProgram)
      },
    }

    // Only join after decoding the first snapshot. Keep the Effect heartbeat fiber
    // running while prefetches or a newer save are downloading.
    const sessionLoop: Effect.Effect<void, never> = Effect.gen(function* () {
      let failures = 0
      while (!closed) {
        const tick: Effect.Effect<void, SessionError> = Effect.gen(function* () {
          if (!currentVersion) yield* loadVersionEffect('/page', true)
          if (closed) return
          const response = yield* requestEffect('/session', 8000)
          const data: unknown = yield* Effect.tryPromise({
            try: () => response.json(),
            catch: (cause): SessionError => new NetworkError({ cause }),
          })
          if (closed) return
          if (!presence(data)) {
            return yield* Effect.fail(new ViewerFatalError({ message: 'Sheet returned an unreadable guest list. Reload the page to reconnect.' }))
          }
          guests = data.guests
          you = data.you
          setView(v => v.kind === 'ready'
            ? { ...v, info: { ...v.info, guests, you }, status: v.status === 'reconnecting' ? 'connected' : v.status }
            : v)
          if (currentVersion && !refreshingVersion && currentVersion !== data.version) {
            refreshingVersion = true
            forkTracked(
              loadVersionEffect('/page/' + activeIndex, false).pipe(
                Effect.catch((error: SessionError) => Effect.sync(() => {
                  if (closed) return
                  if (error instanceof ViewerFatalError) fail(error.message)
                  else setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
                })),
                Effect.ensuring(Effect.sync(() => { refreshingVersion = false })),
              ),
            )
          }
          failures = 0
        })

        let fatal = false
        yield* tick.pipe(
          Effect.catch((error: SessionError) => Effect.sync(() => {
            if (closed) return
            if (error instanceof ViewerFatalError) {
              fatal = true
              fail(error.message)
              return
            }
            if (++failures >= 3) {
              fatal = true
              fail('The owner may have stopped sharing or gone offline. Check your connection and try again.')
              return
            }
            setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
          })),
        )
        if (closed || fatal) return
        yield* Effect.sleep(Duration.millis(currentVersion ? 2500 : 1500))
      }
    })

    forkTracked(sessionLoop)

    return () => {
      closed = true
      if (initialFiber) {
        Effect.runFork(Fiber.interrupt(initialFiber))
        initialFiber = undefined
      }
      stopAllFibers()
      pageCache?.clear()
      for (const old of retiring) old.clear()
      retiring.length = 0
    }
  }, [])

  return {
    view,
    choose: (index: number) => actionsRef.current.choose(index),
    prefetch: (index: number) => actionsRef.current.prefetch(index),
  }
}
