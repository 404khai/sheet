import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { useViewer, type Guest, type Ready, type Rect } from './session'
import { Artwork, type ArtworkHandle } from './artwork'
import { drag, rebase, wheelCamera, zoom, type Camera, type Point, type Viewport } from './camera'
import { cssVariables, palette } from './theme'

const icons = import.meta.glob<string>('../../native/apps/sheet/icons/glyphwork/solid/{sidebar,layers,file,eye,hash,type,shapes,image,toggle-left,component,minus,plus,viewfinder,hand,moon,sun,link,git-branch,alert-circle,users,check,chevron-down,chevron-right}.svg', {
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
  const [pagesOpen, showPages] = useState(() => info.pages.length > 1)
  const colors = useMemo(() => palette(dark, info.accent), [dark, info.accent])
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
  const viewport = { width, height, layers: page.layers }
  const [, , w, h] = page.region
  const selected = selection === undefined ? undefined : page.layers[selection]?.[1]
  const fitted = fit(selected ?? [0, 0, w, h], width, height)
  const cameraRef = useRef(fitted)
  const previous = useRef({ index, region: page.region })
  if (previous.current.index !== index) manualRef.current = false
  if (!manualRef.current) cameraRef.current = fitted
  else if (previous.current.region !== page.region) cameraRef.current = rebase(cameraRef.current, previous.current.region, page.region)
  previous.current = { index, region: page.region }

  useLayoutEffect(() => {
    if (!manualRef.current && percentRef.current) {
      percentRef.current.textContent = formatZoom(fitted.z)
    }
  }, [index, fitted.z])

  const schedulePaint = (next: Camera, interacting: boolean) => {
    if (next === cameraRef.current) return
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
    schedulePaint(zoom(cameraRef.current, factor, width / 2, height / 2, viewport), false)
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
    choose(nextIndex)
    if (nextIndex === index) {
      focus()
      return
    }
    select(undefined)
    if (innerWidth <= 720) showSidebar(false)
  }
  const move = useEffectEvent((adjust: (current: Camera, viewport: Viewport) => Camera) => {
    schedulePaint(adjust(cameraRef.current, viewport), true)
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
      move((c, v) => wheelCamera(c, event, getBounds(), v))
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
      move((c, v) => zoom(c, factor, x, y, v))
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
  const pageName = info.pages[index] ?? 'Page'
  const toggle = <button className="control round toggle" aria-label={sidebar ? 'Hide layers' : 'Show layers'} title={sidebar ? 'Hide layers' : 'Show layers'}
    aria-expanded={sidebar} data-on={sidebar} onClick={() => showSidebar(!sidebar)}><Icon name="sidebar" /></button>
  return <main className={dark ? 'dark' : 'light'} style={cssVariables(colors)}>
    {sidebar && <>
      <button className="scrim" aria-label="Close sidebar" onClick={() => showSidebar(false)} />
      <aside>
        <div className="head">
          {toggle}
          <div className="title" title={info.name}>{info.name}</div>
        </div>
        <div className="tabs" role="tablist" aria-label="Navigator">
          <Tab name="Layers" glyph="layers" active={!people} onClick={() => showPeople(false)} />
          <Tab name={'Guests · ' + guests.length} glyph="users" active={people} onClick={() => showPeople(true)} />
        </div>
        {people ? <div className="pane" key="guests">
          <h2>Viewing now</h2>
          <div className="list">{guests.map(g => <div className="row visitor" key={g.name}>
            <Avatar guest={g} /><span>{g.name}</span>{g.name === info.you && <small>You</small>}
          </div>)}</div>
        </div> : <div className="pane" key="layers">
          <div className="pages-head">
            <button className="switch" aria-expanded={pagesOpen} title={pagesOpen ? 'Hide pages' : 'Switch page'}
              onClick={() => showPages(!pagesOpen)}>
              <span>{pagesOpen ? 'Pages' : pageName}</span><Icon name={pagesOpen ? 'chevron-down' : 'chevron-right'} />
            </button>
          </div>
          {pagesOpen && <div className="list pages">{info.pages.map((name, i) => <button className="row" key={i} aria-current={index === i}
            onPointerEnter={() => prefetch(i)}
            onFocus={() => prefetch(i)}
            onPointerDown={() => prefetch(i)}
            onClick={() => switchPage(i)}><Icon name="file" /><span>{name}</span>{index === i && <Icon name="check" />}</button>)}</div>}
          <hr />
          <div className="list layers">{page.layers.map(([name, , glyph], i) => <button className="row" key={i} data-glyph={glyph}
            aria-current={selection === i} onClick={() => focus(i)}><Icon name={glyph} /><span>{name}</span></button>)}
            {!page.layers.length && <p>This page has no visible layers.</p>}
          </div>
        </div>}
        <footer>
          <span className="branch" title={'Branch · ' + info.branch}><Icon name="git-branch" /><span>{info.branch}</span></span>
          <span className="readonly control" title="Anyone with the link can view"><Icon name="eye" />View only</span>
        </footer>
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
          schedulePaint(drag(cameraRef.current, previous, point, other, viewport), true)
        }}>
        <Artwork handle={artworkRef} page={page} index={index} name={pageName}
          cameraRef={cameraRef} width={width} height={height} status={status} colors={colors} selected={selected} />
      </div>
      {!sidebar && <div className="corner">
        {toggle}
        <div className="control name" title={info.name}><span>{info.name}</span><small>{pageName}</small></div>
      </div>}
      <div className="controls">
        <button className="control guests" title="Show guests" aria-label={'Show ' + guests.length + ' guests'} onClick={togglePeople}>
          {!guests.length && <Icon name="users" />}
          {guests.slice(0, 3).map(g => <Avatar key={g.name} guest={g} />)}
          {guests.length > 3 && <span>+{guests.length - 3}</span>}
        </button>
        <div className="control zoom">
          <button aria-label="Zoom out" title="Zoom out (−)" onClick={() => changeZoom(0.8)}><Icon name="minus" /></button>
          <button ref={percentRef} className="percent" title="Actual size" onClick={() => changeZoom(1 / cameraRef.current.z)}>{formatZoom(cameraRef.current.z)}</button>
          <button aria-label="Zoom in" title="Zoom in (+)" onClick={() => changeZoom(1.25)}><Icon name="plus" /></button>
        </div>
        <button className="control square" aria-label="Switch theme" title="Switch theme" onClick={() => setDark(!dark)}><Icon name={dark ? 'sun' : 'moon'} /></button>
      </div>
      {status === 'reconnecting' && <div className="control connection" role="status">
        <i className="spinner" aria-hidden="true" />Reconnecting…
      </div>}
      <div className="control toolbar">
        <span className="tool active" title="Drag or scroll to pan. Pinch or Ctrl/⌘ + scroll to zoom."><Icon name="hand" /></span>
        <span className="rule" />
        <button className="tool" onClick={() => focus()} aria-label="Fit page" title="Fit page (0)"><Icon name="viewfinder" /></button>
      </div>
    </section>
  </main>
}

function Tab({ name, glyph, active, onClick }: { name: string; glyph: string; active: boolean; onClick: () => void }) {
  return <button role="tab" aria-selected={active} className={active ? 'tab control' : 'tab'} title={active ? undefined : name}
    aria-label={name} onClick={onClick}><Icon name={glyph} />{active && <span>{name}</span>}</button>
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
