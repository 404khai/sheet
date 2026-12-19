import { useEffect, useState } from 'react'

export type Guest = { name: string; color: number }
export type Rect = [number, number, number, number]
const glyphs = ['hash', 'type', 'shapes', 'image', 'link', 'toggle-left', 'component', 'viewfinder'] as const
type Glyph = typeof glyphs[number]
type Page = { region: Rect; layers: [string, Rect, Glyph][]; version: string; image: ImageBitmap }
type Metadata = Omit<Page, 'image'> & { name: string; branch: string; pages: string[]; index: number; mime: 'image/png' | 'image/webp' }
type Presence = { guests: Guest[]; you: string; version: string }
type Session = Pick<Metadata, 'name' | 'branch' | 'pages'> & Pick<Presence, 'guests' | 'you'>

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
window.addEventListener('hashchange', () => location.reload())

export type Ready = { kind: 'ready'; info: Session; index: number; page: Page; status: 'switching' | 'reconnecting' | 'connected' }
type View =
  | { kind: 'loading'; slow: boolean }
  | { kind: 'error'; message: string }
  | Ready

class ViewerError extends Error {}

async function request(path: string, signal: AbortSignal, version?: string) {
  const headers = new Headers({ Authorization: 'Bearer ' + token })
  if (version !== undefined) headers.set('X-Sheet-Version', version)
  if (path === '/session') headers.set('X-Sheet-Guest', guest)
  const response = await fetch(location.pathname + path, {
    headers, cache: 'no-store', redirect: 'error', signal,
  })
  if (response.status === 403 || response.status === 410) throw new ViewerError('This link is no longer active. Ask the owner for a new one.')
  if (response.status === 429) throw new ViewerError('This design has reached its guest limit. Try again in a moment.')
  if (response.status === 503) throw new ViewerError('Sheet could not render this page. Ask the owner to check the design.')
  if (!response.ok && !(version !== undefined && response.status === 409)) throw new Error()
  return response
}

export async function loadTile(path: string, version: string, signal: AbortSignal) {
  const response = await request('/tile/' + path, signal, version)
  // The next heartbeat will fetch the new overview and invalidate the tile grid.
  if (response.status === 409) return
  return createImageBitmap(await response.blob())
}

async function loadPage(path: string, signal: AbortSignal) {
  const response = await request(path, signal)
  const bytes = new Uint8Array(await response.arrayBuffer())
  const split = bytes.indexOf(10)
  if (split < 0) throw new ViewerError('The page download was incomplete. Try opening the link again.')
  const data: unknown = JSON.parse(new TextDecoder().decode(bytes.subarray(0, split)))
  if (!snapshot(data)) throw new ViewerError('Sheet returned an incomplete page. Ask the owner to reopen the design.')
  const image = await createImageBitmap(new Blob([bytes.subarray(split + 1)], { type: data.mime }))
  if (signal.aborted) {
    image.close()
    signal.throwIfAborted()
  }
  return { ...data, image }
}

export function useViewer() {
  const [view, setView] = useState<View>({ kind: 'loading', slow: false })
  const [choice, setChoice] = useState<number>()
  function choose(index: number) {
    if (view.kind !== 'ready' || index === choice || (index === view.index && view.status === 'connected')) return
    setView({ ...view, status: 'switching' })
    setChoice(index)
  }
  useEffect(() => {
    if (!/^[\w-]{43}$/.test(token) || !/^\/design\/[\w-]+$/.test(location.pathname)) {
      setView({ kind: 'error', message: 'Ask the owner for the complete link, including everything after #.' })
      return
    }
    const controller = new AbortController()
    const { signal } = controller
    let timer: number
    let current: (Metadata & { image: ImageBitmap }) | undefined
    let busy = false
    let failures = 0
    const fail = (message: string) => {
      if (signal.aborted) return
      controller.abort()
      document.title = 'Shared design · Sheet'
      setView({ kind: 'error', message })
    }
    const slow = window.setTimeout(() => {
      setView(v => v.kind === 'loading' ? { kind: 'loading', slow: true } : v)
    }, 3500)
    const deadline = window.setTimeout(() => fail('The design took too long to load. Check your connection and ask the owner to keep Sheet open.'), 30000)
    let guests: Guest[] = []
    let you = ''
    const refresh = async (path: string) => {
      busy = true
      try {
        const page = await loadPage(path, AbortSignal.any([signal, AbortSignal.timeout(30000)]))
        clearTimeout(slow)
        clearTimeout(deadline)
        const previous = current
        current = page
        if (previous) window.setTimeout(() => previous.image.close(), 500)
        document.title = page.name + ' · Sheet'
        const { name, branch, pages, index } = page
        setView({ kind: 'ready', info: { name, branch, pages, guests, you }, index, page, status: 'connected' })
      } finally {
        busy = false
      }
    }
    // Only join after decoding the first snapshot. Keep the heartbeat running
    // while the higher-resolution artwork or a newer save is downloading.
    const poll = async () => {
      try {
        if (!current) await refresh(choice === undefined ? '/page' : '/page/' + choice)
        const response = await request('/session', AbortSignal.any([signal, AbortSignal.timeout(8000)]))
        const data: unknown = await response.json()
        if (signal.aborted) return
        if (!presence(data)) throw new ViewerError('Sheet returned an unreadable guest list. Reload the page to reconnect.')
        guests = data.guests
        you = data.you
        setView(v => v.kind === 'ready' ? { ...v, info: { ...v.info, guests, you }, status: 'connected' } : v)
        if (current && !busy && current.version !== data.version) {
          void refresh('/page/' + (choice ?? current.index)).catch(error => {
            if (signal.aborted) return
            if (error instanceof ViewerError) return fail(error.message)
            setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
          })
        }
        failures = 0
      } catch (error) {
        if (signal.aborted) return
        if (error instanceof ViewerError) return fail(error.message)
        if (++failures >= 3) return fail('The owner may have stopped sharing or gone offline. Check your connection and try again.')
        setView(v => v.kind === 'ready' ? { ...v, status: 'reconnecting' } : v)
      }
      timer = window.setTimeout(poll, current ? 2500 : 1500)
    }
    void poll()
    return () => { controller.abort(); clearTimeout(timer); clearTimeout(slow); clearTimeout(deadline); current?.image.close() }
  }, [choice])
  return { view, choose }
}
