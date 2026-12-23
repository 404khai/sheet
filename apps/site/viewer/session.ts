import { Data, Effect, Fiber } from 'effect'
import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from 'react'
import { createPageCache, type PageReady } from './pages.ts'
import { isAccent, type Accent } from './theme.ts'

export type Guest = { name: string; color: number }
export type Rect = [number, number, number, number]
const glyphs = ['hash', 'type', 'shapes', 'image', 'link', 'toggle-left', 'component', 'viewfinder'] as const
type Geometry = { region: Rect; layers: [string, Rect, typeof glyphs[number]][]; motion?: Rect[] }
type Page = Geometry & { version: string; index: number }
type Session = { name: string; branch: string; pages: string[]; guests: Guest[]; you: string; accent: Accent }
type Snapshot = Page & Pick<Session, 'name' | 'branch' | 'pages'> & { mime: 'image/png' | 'image/webp' }
type Presence = Pick<Session, 'guests' | 'you'> & { version: string; accent?: unknown }
type Cache = ReturnType<typeof createPageCache<Page, SessionError>>
export type Ready = { kind: 'ready'; info: Session; index: number; page: PageReady<Page>; status: 'reconnecting' | 'connected' }
type View =
  | { kind: 'loading'; slow: boolean }
  | { kind: 'error'; message: string }
  | (Ready & { cache: Cache })

class ViewerFatalError extends Data.TaggedError('ViewerFatalError')<{ readonly message: string }> {}
class SnapshotChanged extends Data.TaggedError('SnapshotChanged') {}
class NetworkError extends Data.TaggedError('NetworkError')<{ readonly cause: unknown }> {}
type SessionError = ViewerFatalError | SnapshotChanged | NetworkError
const incomplete = () => new ViewerFatalError({ message: 'Sheet returned an incomplete page. Ask the owner to reopen the design.' })
const asError = (cause: unknown) => cause instanceof ViewerFatalError || cause instanceof SnapshotChanged ? cause : new NetworkError({ cause })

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
  return record(value) && rect(value.region) && (value.motion === undefined || (Array.isArray(value.motion) && value.motion.every(rect)))
    && Array.isArray(value.layers) && value.layers.every((l: unknown) =>
    Array.isArray(l) && typeof l[0] === 'string' && rect(l[1]) && glyphs.some(name => name === l[2]))
}

function snapshot(value: unknown): value is Snapshot {
  return record(value) && typeof value.name === 'string' && typeof value.branch === 'string'
    && typeof value.version === 'string' && Array.isArray(value.pages)
    && value.pages.every((p: unknown) => typeof p === 'string')
    && typeof value.index === 'number' && Number.isSafeInteger(value.index) && value.index >= 0 && value.index < value.pages.length
    && (value.mime === 'image/png' || value.mime === 'image/webp')
    && geometry(value)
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
      if (response.status === 409 && version === undefined) throw new SnapshotChanged()
      if (!response.ok && !(version !== undefined && response.status === 409)) throw new Error()
      return read(response, signal)
    },
    catch: asError,
  }).pipe(Effect.timeout(path === '/session' ? 8000 : 30000), Effect.mapError(asError))
}

async function decode(blob: Blob, signal: AbortSignal, options?: ImageBitmapOptions) {
  const image = await createImageBitmap(blob, options)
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

async function packet(response: Response) {
  const bytes = new Uint8Array(await response.arrayBuffer())
  const split = bytes.indexOf(10)
  if (split < 0) throw incomplete()
  const meta: unknown = JSON.parse(new TextDecoder().decode(bytes.subarray(0, split)))
  return { meta, pixels: bytes.subarray(split + 1) }
}

type Pair = [number, number]
type ShaderInputs = {
  program: string; speed: number; frame: number; size: Pair; corners: [Pair, Pair, Pair]
  uniforms: Record<string, number | number[]>
}

function shaderInputs(value: unknown): value is ShaderInputs {
  const pair = (v: unknown): v is Pair => Array.isArray(v) && v.length === 2 && v.every(Number.isFinite)
  return record(value) && typeof value.program === 'string' && Number.isFinite(value.speed) && Number.isFinite(value.frame)
    && pair(value.size) && value.size.every(n => n > 0)
    && Array.isArray(value.corners) && value.corners.length === 3 && value.corners.every(pair)
    && record(value.uniforms) && Object.entries(value.uniforms).every(([key, v]) =>
      /^u_\w+$/.test(key) && (Number.isFinite(v) || (Array.isArray(v) && v.length <= 40
        && (v.length === 2 || (v.length > 0 && v.length % 4 === 0)) && v.every(Number.isFinite))))
}

export function loadShader(page: number, slot: number, version: string, signal: AbortSignal) {
  return Effect.runPromise(request('/shader/' + page + '/' + slot, async (response, inner) => {
    if (response.status === 409) return
    const { meta, pixels } = await packet(response)
    if (meta === null) return
    if (!shaderInputs(meta)) throw incomplete()
    const mask = pixels.length ? await decode(new Blob([pixels], { type: 'image/png' }), inner,
      { premultiplyAlpha: 'none', colorSpaceConversion: 'none' }) : undefined
    return { ...meta, mask }
  }, 'auto', version), { signal })
}

async function readSnapshot(response: Response) {
  const { meta, pixels } = await packet(response)
  if (!snapshot(meta)) throw incomplete()
  const { name, branch, pages, version, region, layers, motion, index } = meta
  return { name, branch, pages, meta: { version, region, layers, motion, index }, blob: new Blob([pixels], { type: meta.mime }) }
}

// Let the first visible page paint without waiting for a whole-document atlas.
const openDesign = (target?: number) => request(target === undefined ? '/fast' : '/fast/' + target, async (response, signal) => {
  const { meta, blob, pages, branch, name } = await readSnapshot(response)
  const { version, index } = meta
  const image = await decode(blob, signal)
  const cache = createPageCache<Page, SessionError>({
    fetchPage: (i, signal, high) => Effect.runPromise(request('/fast/' + i, readSnapshot, high ? 'high' : 'low'), { signal }),
    decodeBlob: blob => createImageBitmap(blob),
    accept: (page, i) => page.version === version && page.index === i,
    mapError: asError,
  })
  cache.seed(index, meta, blob, image)
  return { name, branch, pages, index, version, cache }
}, 'high')

let initial = validUrl ? Effect.runFork(openDesign()) : undefined

// Keep one version wait and at most one live snapshot in flight. A switch made
// during a render takes precedence over the older response, even on slow links.
export function connectViewer(setView: Dispatch<SetStateAction<View>>) {
  if (!validUrl) {
    setView({ kind: 'error', message: 'Ask the owner for the complete link, including everything after #.' })
    return
  }
  let version = ''
  let failures = 0
  let joined = false
  let accent = rememberedAccent()
  let current: Cache | undefined
  let wanted: number | undefined
  let displayed: number | undefined
  const controller = new AbortController()
  let first = initial
  initial = undefined
  const run = <A, E>(effect: Effect.Effect<A, E>) => Effect.runFork(effect, { signal: controller.signal })
  const stop = () => {
    controller.abort()
    if (first) Effect.runFork(Fiber.interrupt(first))
  }
  const fail = (message: string) => {
    if (controller.signal.aborted) return
    stop()
    document.title = 'Shared design · Sheet'
    setView({ kind: 'error', message })
  }
  const reconnect = (error: SessionError) => Effect.sync(() => {
    if (controller.signal.aborted || error instanceof SnapshotChanged) return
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
    const target = wanted
    const book = first ? yield* Fiber.join(first) : yield* openDesign(target)
    if (controller.signal.aborted || target !== wanted) return book.cache.clear()
    const { name, branch, pages, index, cache } = book
    const page = cache.select(index)
    if (!page) {
      cache.clear()
      return yield* Effect.fail(incomplete())
    }
    version = book.version
    current = cache
    wanted = index
    displayed = index
    document.title = name + ' · Sheet'
    setView(v => {
      const guests = v.kind === 'ready' ? v.info.guests : []
      const you = v.kind === 'ready' ? v.info.you : ''
      return { kind: 'ready', info: { name, branch, pages, guests, you, accent }, index, page, cache, status: 'connected' }
    })
    if (target === undefined) {
      yield* Fiber.interrupt(slow)
      yield* Fiber.interrupt(deadline)
      if (pages.length <= 8) cache.prefetchAll(pages.length, index)
      else {
        if (index > 0) cache.prioritize(index - 1)
        if (index + 1 < pages.length) cache.prioritize(index + 1)
      }
    }
  })
  const tick = Effect.gen(function* () {
    if (!version) yield* refresh.pipe(Effect.ensuring(Effect.sync(() => { first = undefined })))
    const data: unknown = yield* request('/session', res => res.json(), 'high', joined ? version : undefined)
    if (!presence(data)) return yield* Effect.fail(new ViewerFatalError({ message: 'Sheet returned an unreadable guest list. Reload the page to reconnect.' }))
    joined = true
    const { guests, you } = data
    const nextAccent = isAccent(data.accent) ? data.accent : 'mono'
    if (accent !== nextAccent) {
      accent = nextAccent
      try { localStorage.setItem('sheet-accent', accent) } catch {}
    }
    setView(v => {
      if (v.kind !== 'ready') return v
      const previous = v.info.guests
      if (v.status === 'connected' && v.info.accent === nextAccent && v.info.you === you && previous.length === guests.length
        && guests.every((g, i) => g.name === previous[i].name && g.color === previous[i].color)) return v
      return { ...v, info: { ...v.info, guests, you, accent: nextAccent }, status: 'connected' }
    })
    if (version !== data.version) {
      // A burst of saves only needs the newest available pixels.
      yield* Effect.sleep(75)
      yield* refresh
    }
    failures = 0
  })
  run(Effect.forever(tick.pipe(Effect.catch(reconnect), Effect.andThen(Effect.suspend(() => Effect.sleep(failures ? 1500 : 100))))))

  function choose(index: number) {
    const cache = current
    if (!cache || index === wanted) return
    wanted = index
    const show = (page: PageReady<Page> | undefined) => {
      if (!page || current !== cache || index !== wanted || controller.signal.aborted) return
      cache.setActive(index)
      displayed = index
      setView(v => v.kind === 'ready' && v.cache === cache ? { ...v, index, page } : v)
    }
    const ready = cache.select(index)
    if (ready) return show(ready)
    run(cache.ensureReadyEffect(index).pipe(
      Effect.tap(page => Effect.sync(() => show(page))),
      Effect.catch(error => {
        if (current !== cache || wanted !== index) return Effect.void
        if (error instanceof SnapshotChanged) return Effect.void
        wanted = displayed
        return reconnect(error)
      }),
    ))
  }
  return { choose, stop }
}

export function useViewer() {
  const [view, setView] = useState<View>({ kind: 'loading', slow: false })
  const connection = useRef<ReturnType<typeof connectViewer>>(undefined)
  const cache = view.kind === 'ready' ? view.cache : undefined

  useEffect(() => {
    connection.current = connectViewer(setView)
    return () => connection.current?.stop()
  }, [])
  useEffect(() => () => cache?.clear(), [cache])

  return { view, choose: (index: number) => connection.current?.choose(index), prefetch: (index: number) => cache?.prioritize(index) }
}
