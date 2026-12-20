import { Data, Effect, Fiber } from 'effect'
import { useEffect, useState } from 'react'
import { createPageCache, type PageReady } from './pages'
import { isAccent, type Accent } from './theme'

export type Guest = { name: string; color: number }
export type Rect = [number, number, number, number]
const glyphs = ['hash', 'type', 'shapes', 'image', 'link', 'toggle-left', 'component', 'viewfinder'] as const
type Geometry = { region: Rect; layers: [string, Rect, typeof glyphs[number]][] }
type Page = Geometry & { version: string; index: number; crop?: Rect }
type Session = { name: string; branch: string; pages: string[]; guests: Guest[]; you: string; accent: Accent }
type Header = Pick<Session, 'name' | 'branch' | 'pages'> & {
  index: number; version: string; mime: 'image/png' | 'image/webp'
}
type Snapshot = Header & (Geometry | { previews: (Geometry & { crop: Rect })[] })
type Presence = Pick<Session, 'guests' | 'you'> & { version: string; accent?: unknown }
type Cache = ReturnType<typeof createPageCache<Page, SessionError>>
export type Ready = { kind: 'ready'; info: Session; index: number; page: PageReady<Page>; status: 'reconnecting' | 'connected' }
type View =
  | { kind: 'loading'; slow: boolean }
  | { kind: 'error'; message: string }
  | (Ready & { cache: Cache })

class ViewerFatalError extends Data.TaggedError('ViewerFatalError')<{ readonly message: string }> {}
class NetworkError extends Data.TaggedError('NetworkError')<{ readonly cause: unknown }> {}
type SessionError = ViewerFatalError | NetworkError
const incomplete = () => new ViewerFatalError({ message: 'Sheet returned an incomplete page. Ask the owner to reopen the design.' })
const asError = (cause: unknown) => cause instanceof ViewerFatalError ? cause : new NetworkError({ cause })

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

function geometry(value: unknown): value is Geometry {
  return record(value) && rect(value.region) && Array.isArray(value.layers) && value.layers.every((l: unknown) =>
    Array.isArray(l) && typeof l[0] === 'string' && rect(l[1]) && glyphs.some(name => name === l[2]))
}

function snapshot(value: unknown): value is Snapshot {
  return record(value) && typeof value.name === 'string' && typeof value.branch === 'string'
    && typeof value.version === 'string' && Array.isArray(value.pages)
    && value.pages.every((p: unknown) => typeof p === 'string')
    && typeof value.index === 'number' && Number.isSafeInteger(value.index) && value.index >= 0 && value.index < value.pages.length
    && (value.mime === 'image/png' || value.mime === 'image/webp')
    && (value.previews === undefined ? geometry(value) : Array.isArray(value.previews)
      && value.previews.length === value.pages.length && value.previews.every((p: unknown) =>
        record(p) && rect(p.crop) && p.crop.every(Number.isSafeInteger) && geometry(p)))
}

// The owner's accent arrives with the first heartbeat; reuse the last one meanwhile.
function rememberedAccent(): Accent {
  try {
    const stored = localStorage.getItem('sheet-accent')
    return isAccent(stored) ? stored : 'mono'
  } catch { return 'mono' }
}

const token = location.hash.slice(1)
const guest = crypto.randomUUID().replaceAll('-', '')
const validUrl = /^[\w-]{43}$/.test(token) && /^\/design\/[\w-]+$/.test(location.pathname)
window.addEventListener('hashchange', () => location.reload())

function request<A>(path: string, read: (res: Response, signal: AbortSignal) => Promise<A>,
  priority: RequestPriority = 'auto', version?: string) {
  return Effect.tryPromise({
    try: async signal => {
      const headers = new Headers({ Authorization: 'Bearer ' + token })
      if (version !== undefined) headers.set('X-Sheet-Version', version)
      if (path === '/session') headers.set('X-Sheet-Guest', guest)
      const response = await fetch(location.pathname + path, { headers, cache: 'no-store', redirect: 'error', signal, priority })
      if (response.status === 403 || response.status === 410) throw new ViewerFatalError({ message: 'This link is no longer active. Ask the owner for a new one.' })
      if (response.status === 429) throw new ViewerFatalError({ message: 'This design has reached its guest limit. Try again in a moment.' })
      if (response.status === 503) throw new ViewerFatalError({ message: 'Sheet could not render this page. Ask the owner to check the design.' })
      if (!response.ok && !(version !== undefined && response.status === 409)) throw new Error()
      return read(response, signal)
    },
    catch: asError,
  }).pipe(Effect.timeout(path === '/session' ? 8000 : 30000), Effect.mapError(asError))
}

async function decode(blob: Blob, signal: AbortSignal) {
  const image = await createImageBitmap(blob)
  if (signal.aborted) {
    image.close()
    signal.throwIfAborted()
  }
  return image
}

export function loadTile(path: string, version: string, signal: AbortSignal) {
  return Effect.runPromise(request('/tile/' + path, async (response, inner) => {
    if (response.status === 409) return
    return decode(await response.blob(), inner)
  }, 'auto', version), { signal })
}

async function readSnapshot(response: Response) {
  const bytes = new Uint8Array(await response.arrayBuffer())
  const split = bytes.indexOf(10)
  if (split < 0) throw incomplete()
  const meta: unknown = JSON.parse(new TextDecoder().decode(bytes.subarray(0, split)))
  if (!snapshot(meta)) throw incomplete()
  return { meta, blob: new Blob([bytes.subarray(split + 1)], { type: meta.mime }) }
}

const openDesign = request('/previews', async (response, signal) => {
  const { meta, blob } = await readSnapshot(response)
  const { version, index, pages, branch, name } = meta
  if (!('previews' in meta) && pages.length !== 1) throw incomplete()
  const image = await decode(blob, signal)
  const previews: Page[] = 'previews' in meta
    ? meta.previews.map((p, index) => ({ ...p, version, index }))
    : [{ region: meta.region, layers: meta.layers, version, index }]
  if (previews.some(({ crop }) => crop && (crop[0] < 0 || crop[1] < 0
    || crop[0] + crop[2] > image.width || crop[1] + crop[3] > image.height))) {
    image.close()
    throw incomplete()
  }
  const cache = createPageCache<Page, SessionError>({
    previews: { image, pages: previews },
    fetchPage: (i, signal, high) => Effect.runPromise(request('/fast/' + i, async res => {
      const { meta, blob } = await readSnapshot(res)
      if ('previews' in meta) throw incomplete()
      const { version, region, layers, index } = meta
      return { meta: { version, region, layers, index }, blob }
    }, high ? 'high' : 'low'), { signal }),
    decodeBlob: blob => createImageBitmap(blob),
    accept: (page, i) => page.version === version && page.index === i,
    mapError: asError,
  })
  return { name, branch, pages, index, version, cache }
}, 'high')

let initial = validUrl ? Effect.runFork(openDesign) : undefined

export function useViewer() {
  const [view, setView] = useState<View>({ kind: 'loading', slow: false })
  const cache = view.kind === 'ready' ? view.cache : undefined
  const index = view.kind === 'ready' ? view.index : -1
  const preview = view.kind === 'ready' && !!view.page.crop

  useEffect(() => {
    if (!validUrl) {
      setView({ kind: 'error', message: 'Ask the owner for the complete link, including everything after #.' })
      return
    }
    let version = ''
    let failures = 0
    let refreshing = false
    let closed = false
    const controller = new AbortController()
    const first = initial
    initial = undefined
    const run = <A, E>(effect: Effect.Effect<A, E>) => Effect.runFork(effect, { signal: controller.signal })
    const stop = () => {
      closed = true
      controller.abort()
      if (first) Effect.runFork(Fiber.interrupt(first))
    }
    const fail = (message: string) => {
      if (closed) return
      stop()
      document.title = 'Shared design · Sheet'
      setView({ kind: 'error', message })
    }
    const reconnect = (error: SessionError) => Effect.sync(() => {
      if (closed) return
      if (error instanceof ViewerFatalError) return fail(error.message)
      if (++failures >= 3) return fail('The owner may have stopped sharing or gone offline. Check your connection and try again.')
      setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
    })
    const slow = run(Effect.sleep(3500).pipe(Effect.tap(() => Effect.sync(() => {
      setView(v => v.kind === 'loading' ? { ...v, slow: true } : v)
    }))))
    const deadline = run(Effect.sleep(30000).pipe(Effect.tap(() => Effect.sync(() => {
      fail('The design took too long to load. Check your connection and ask the owner to keep Sheet open.')
    }))))
    const refresh = Effect.gen(function* () {
      const book = !version && !failures && first ? yield* Fiber.join(first) : yield* openDesign
      if (closed) return book.cache.clear()
      version = book.version
      document.title = book.name + ' · Sheet'
      setView(v => {
        const active = v.kind === 'ready' && v.index < book.pages.length ? v.index : book.index
        const page = book.cache.select(active)
        if (!page) return v
        const { name, branch, pages } = book
        const guests = v.kind === 'ready' ? v.info.guests : []
        const you = v.kind === 'ready' ? v.info.you : ''
        const accent = v.kind === 'ready' ? v.info.accent : rememberedAccent()
        return { kind: 'ready', info: { name, branch, pages, guests, you, accent }, index: active, page, cache: book.cache, status: 'connected' }
      })
      yield* Fiber.interrupt(slow)
      yield* Fiber.interrupt(deadline)
    })
    const tick = Effect.gen(function* () {
      if (!version) yield* refresh
      const data: unknown = yield* request('/session', response => response.json(), 'high')
      if (!presence(data)) return yield* Effect.fail(new ViewerFatalError({ message: 'Sheet returned an unreadable guest list. Reload the page to reconnect.' }))
      const { guests, you } = data
      const accent = isAccent(data.accent) ? data.accent : 'mono'
      try { localStorage.setItem('sheet-accent', accent) } catch {}
      setView(v => v.kind === 'ready' ? { ...v, info: { ...v.info, guests, you, accent }, status: 'connected' } : v)
      if (!refreshing && version !== data.version) {
        refreshing = true
        run(refresh.pipe(Effect.catch(reconnect), Effect.ensuring(Effect.sync(() => { refreshing = false }))))
      }
      failures = 0
    })
    run(Effect.forever(tick.pipe(Effect.catch(reconnect), Effect.andThen(Effect.suspend(() => Effect.sleep(version ? 2500 : 1500))))))
    return stop
  }, [])

  useEffect(() => () => cache?.clear(), [cache])

  useEffect(() => {
    if (!cache || !preview) return
    const fiber = Effect.runFork(cache.ensureReadyEffect(index).pipe(
      Effect.tap(page => Effect.sync(() => {
        if (page) setView(v => v.kind === 'ready' && v.cache === cache && v.index === index ? { ...v, page } : v)
      })),
      Effect.ignore,
    ))
    return () => { Effect.runFork(Fiber.interrupt(fiber)) }
  }, [cache, index, preview])

  useEffect(() => {
    if (view.kind === 'ready') view.cache.prefetchAll(view.info.pages.length, view.index)
  }, [cache])

  function choose(index: number) {
    if (view.kind !== 'ready' || view.index === index) return
    const page = view.cache.select(index)
    if (page) setView(v => v.kind === 'ready' && v.cache === view.cache ? { ...v, index, page } : v)
  }

  return { view, choose, prefetch: (index: number) => cache?.prioritize(index) }
}
