import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { useViewer, type Guest, type Ready, type Rect } from './session'
import { Artwork, type ArtworkHandle } from './artwork'
import { drag, wheelCamera, zoom, type Camera, type Point } from './camera'

const icons = import.meta.glob<string>('../../native/apps/sheet/icons/glyphwork/solid/{sidebar,layers,file,eye,hash,type,shapes,image,toggle-left,component,minus,plus,viewfinder,hand,moon,sun,link,git-branch,alert-circle,users}.svg', {
  eager: true, query: '?inline', import: 'default',
})

function Icon({ name }: { name: string }) {
  const src = icons['../../native/apps/sheet/icons/glyphwork/solid/' + name + '.svg']
  return <i data-icon={name} aria-hidden="true" style={{ maskImage: 'url("' + src + '")' }} />
}

function Avatar({ guest }: { guest: Guest }) {
  return <span title={guest.name} className={'avatar tone-' + guest.color}>{guest.name.split(' ').map(word => word[0])}</span>
}

function fit([x, y, w, h]: Rect, width: number, height: number): Camera {
  const pad = width < 600 ? 40 : 128
  const z = Math.max(0.001, Math.min(1, (width - pad) / w, (height - 128) / h))
  return { x: (width - w * z) / 2 - x * z, y: (height - h * z) / 2 - y * z, z }
}

function formatZoom(z: number) {
  return (z < 0.01 ? (z * 100).toFixed(1) : Math.round(z * 100)) + '%'
}

function Canvas({ info, page, index, choose, prefetch, status }: Ready & { choose: (index: number) => void; prefetch: (index: number) => void }) {
  const [sidebar, showSidebar] = useState(() => innerWidth > 720)
  const [people, showPeople] = useState(false)
  const [dark, setDark] = useState(() => matchMedia('(prefers-color-scheme: dark)').matches)
  const [selection, select] = useState<number>()
  const [size, resize] = useState([0, 0])
  const stage = useRef<HTMLDivElement>(null)
  const artworkRef = useRef<ArtworkHandle>(null)
  const percentRef = useRef<HTMLButtonElement>(null)
  const boundsRef = useRef<DOMRect | null>(null)
  const rafRef = useRef<number>(0)
  const interactingRef = useRef(false)
  const manualRef = useRef(false)
  const pointers = useRef(new Map<number, Point>())
  const width = size[0], height = size[1]
  const [, , w, h] = page.region
  const selected = selection === undefined ? undefined : page.layers[selection]?.[1]
  const fitted = fit(selected ?? [0, 0, w, h], width, height)
  const cameraRef = useRef(fitted)
  if (!manualRef.current) cameraRef.current = fitted

  useLayoutEffect(() => {
    if (!manualRef.current && percentRef.current) {
      percentRef.current.textContent = formatZoom(fitted.z)
    }
  }, [index, fitted.z])

  const schedulePaint = (next: Camera, interacting: boolean) => {
    manualRef.current = true
    cameraRef.current = next
    interactingRef.current = interacting
    if (percentRef.current) percentRef.current.textContent = formatZoom(next.z)
    if (rafRef.current) return
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = 0
      artworkRef.current?.paint(cameraRef.current, interactingRef.current)
    })
  }

  const changeZoom = (factor: number) => {
    schedulePaint(zoom(cameraRef.current, factor, width / 2, height / 2), false)
  }
  function focus(layer?: number) {
    manualRef.current = false
    const target = layer === undefined ? undefined : page.layers[layer]?.[1]
    const next = fit(target ?? [0, 0, w, h], width, height)
    cameraRef.current = next
    if (percentRef.current) percentRef.current.textContent = formatZoom(next.z)
    select(layer)
    artworkRef.current?.paint(next, false)
    if (innerWidth <= 720) showSidebar(false)
  }
  function switchPage(nextIndex: number) {
    if (nextIndex === index) {
      focus()
      return
    }
    manualRef.current = false
    select(undefined)
    if (innerWidth <= 720) showSidebar(false)
    choose(nextIndex)
  }
  const move = useEffectEvent((adjust: (current: Camera) => Camera) => {
    schedulePaint(adjust(cameraRef.current), true)
  })
  const key = useEffectEvent((event: KeyboardEvent) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return
    if (event.key === '0' || event.key === 'Escape' || (event.shiftKey && event.code === 'Digit1')) focus()
    if (event.key === '+' || event.key === '=') changeZoom(1.25)
    if (event.key === '-') changeZoom(0.8)
  })
  useEffect(() => {
    const node = stage.current
    if (!node) return
    const updateBounds = () => { boundsRef.current = node.getBoundingClientRect() }
    const observer = new ResizeObserver(([entry]) => {
      updateBounds()
      resize([entry.contentRect.width, entry.contentRect.height])
    })
    observer.observe(node)
    window.addEventListener('resize', updateBounds)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', updateBounds)
      if (rafRef.current) cancelAnimationFrame(rafRef.current)
    }
  }, [])
  useEffect(() => {
    const node = stage.current
    if (!node) return
    let pinch: number | undefined
    const getBounds = () => boundsRef.current ?? (boundsRef.current = node.getBoundingClientRect())
    const wheel = (event: WheelEvent) => {
      event.preventDefault()
      if (pinch !== undefined && (event.ctrlKey || event.metaKey)) return
      move(c => wheelCamera(c, event, getBounds()))
    }
    // Safari sends a separate, cumulative gesture scale for trackpad pinch.
    const gesture = (event: Event) => {
      event.preventDefault()
      if (pointers.current.size >= 2 || !('scale' in event) || typeof event.scale !== 'number' || !Number.isFinite(event.scale) || event.scale <= 0) return
      const previous = pinch ?? 1
      pinch = event.scale
      if (event.type === 'gesturestart') return
      const factor = event.scale / previous
      const bounds = getBounds()
      const x = 'clientX' in event && typeof event.clientX === 'number' ? event.clientX - bounds.left : bounds.width / 2
      const y = 'clientY' in event && typeof event.clientY === 'number' ? event.clientY - bounds.top : bounds.height / 2
      move(c => zoom(c, factor, x, y))
    }
    const end = () => { pinch = undefined }
    node.addEventListener('wheel', wheel, { passive: false })
    const gestures = ['gesturestart', 'gesturechange']
    for (const name of gestures) node.addEventListener(name, gesture, { passive: false })
    window.addEventListener('gestureend', end, true)
    window.addEventListener('blur', end)
    window.addEventListener('keydown', key)
    return () => {
      node.removeEventListener('wheel', wheel)
      for (const name of gestures) node.removeEventListener(name, gesture)
      window.removeEventListener('gestureend', end, true)
      window.removeEventListener('blur', end)
      window.removeEventListener('keydown', key)
    }
  }, [])
  function togglePeople() {
    if (sidebar && people) showSidebar(false)
    else { showSidebar(true); showPeople(true) }
  }
  const guests = info.guests
  return <main className={dark ? 'dark' : 'light'}>
    <header>
      <button title="Toggle sidebar" aria-label="Toggle sidebar" aria-expanded={sidebar} onClick={() => showSidebar(!sidebar)}><Icon name="sidebar" /></button>
      <span className="rule" />
      <div className="tab" title={info.name}>{info.name}</div>
      <span className="branch"><Icon name="git-branch" />{info.branch}</span>
      <div className="spacer" />
      <button className="stack" title="Show guests" aria-label={'Show ' + guests.length + ' guests'} onClick={togglePeople}>
        {!guests.length && <Icon name="users" />}
        {guests.slice(0, 3).map(g => <Avatar key={g.name} guest={g} />)}
        {guests.length > 3 && <span>+{guests.length - 3}</span>}
      </button>
      <span className="readonly" title="Anyone with the link can view"><Icon name="eye" />View only</span>
      <button aria-label="Switch theme" title="Switch theme" onClick={() => setDark(!dark)}><Icon name={dark ? 'sun' : 'moon'} /></button>
    </header>
    <div className="workspace">
      {sidebar && <>
        <button className="scrim" aria-label="Close sidebar" onClick={() => showSidebar(false)} />
        <aside>
          <div className="switch">
            <button aria-pressed={!people} onClick={() => showPeople(false)}><Icon name="layers" />Layers</button>
            <button aria-pressed={people} onClick={() => showPeople(true)}><Icon name="users" />Guests · {guests.length}</button>
          </div>
          {people ? <>
            <h2>Viewing now</h2>
            <div className="list">{guests.map(g => <div className="visitor" key={g.name}>
              <Avatar guest={g} />{g.name}{g.name === info.you && <small>You</small>}
            </div>)}</div>
          </> : <>
            <h2>Pages</h2>
            <div className="list pages">{info.pages.map((name, i) => <button key={i} aria-current={index === i}
              onPointerEnter={() => prefetch(i)}
              onFocus={() => prefetch(i)}
              onPointerDown={() => prefetch(i)}
              onClick={() => switchPage(i)}><Icon name="file" /><span>{name}</span></button>)}</div>
            <hr />
            <h2>Layers</h2>
            <div className="list">{page.layers.map(([name, , glyph], i) => <button key={i} aria-current={selection === i}
              onClick={() => focus(i)}><Icon name={glyph} /><span>{name}</span></button>)}
              {!page.layers.length && <p>This page has no visible layers.</p>}
            </div>
          </>}
        </aside>
      </>}
      <section>
        <div className="stage" ref={stage} aria-label="Design canvas"
          onDoubleClick={() => focus()}
          onContextMenu={e => e.preventDefault()}
          onPointerDown={e => {
            if (pointers.current.size >= 2) return
            e.currentTarget.setPointerCapture(e.pointerId)
            const bounds = boundsRef.current ?? (boundsRef.current = e.currentTarget.getBoundingClientRect())
            pointers.current.set(e.pointerId, [e.clientX - bounds.left, e.clientY - bounds.top])
          }}
          onPointerUp={e => pointers.current.delete(e.pointerId)}
          onPointerCancel={e => pointers.current.delete(e.pointerId)}
          onLostPointerCapture={e => pointers.current.delete(e.pointerId)}
          onPointerMove={e => {
            const previous = pointers.current.get(e.pointerId)
            if (!previous) return
            const other = Array.from(pointers.current).find(([id]) => id !== e.pointerId)?.[1]
            const bounds = boundsRef.current ?? (boundsRef.current = e.currentTarget.getBoundingClientRect())
            const point: Point = [e.clientX - bounds.left, e.clientY - bounds.top]
            pointers.current.set(e.pointerId, point)
            schedulePaint(drag(cameraRef.current, previous, point, other), true)
          }}>
          <Artwork key={page.version} handle={artworkRef} page={page} index={index} name={info.pages[index]}
            cameraRef={cameraRef} width={width} height={height} status={status} dark={dark} selected={selected} />
        </div>
        {status !== 'connected' && <div className="connection" role="status">
          <i className="spinner" aria-hidden="true" />{status === 'switching' ? 'Opening page…' : 'Reconnecting…'}
        </div>}
        <div className="tools">
          <span title="Drag or scroll to pan. Pinch or Ctrl/⌘ + scroll to zoom." className="hand"><Icon name="hand" /></span>
          <button onClick={() => focus()} aria-label="Fit page" title="Fit page (0)"><Icon name="viewfinder" /></button>
          <span className="rule" />
          <button aria-label="Zoom out" title="Zoom out (−)" onClick={() => changeZoom(0.8)}><Icon name="minus" /></button>
          <button ref={percentRef} className="percent" title="Actual size" onClick={() => changeZoom(1 / cameraRef.current.z)}>{formatZoom(cameraRef.current.z)}</button>
          <button aria-label="Zoom in" title="Zoom in (+)" onClick={() => changeZoom(1.25)}><Icon name="plus" /></button>
        </div>
      </section>
    </div>
  </main>
}

function Viewer() {
  const { view, choose, prefetch } = useViewer()
  if (view.kind === 'ready') return <Canvas {...view} choose={choose} prefetch={prefetch} />
  return <div className="status" role="status">
    {view.kind === 'loading' ? <>
      <i className="spinner" aria-hidden="true" />
      <h1>{view.slow ? 'Preparing the first page…' : 'Opening design…'}</h1>
      {view.slow && <p>Large designs can take a few seconds to render on the owner’s computer.</p>}
    </> : <>
      <Icon name="alert-circle" />
      <h1>Design unavailable</h1>
      <p>{view.message}</p>
      <button onClick={() => location.reload()}>Try again</button>
    </>}
  </div>
}

const root = document.getElementById('root')
if (root) createRoot(root).render(<Viewer />)
