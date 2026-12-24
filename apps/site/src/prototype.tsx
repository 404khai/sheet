import { useLayoutEffect, useRef, useState, type PointerEvent } from 'react'
import { motion, useReducedMotion, useSpring } from 'motion/react'
import { t } from './i18n'
import { Icon } from './icons'
import './prototype.css'

const trails = [
  { name: 'Seceda', location: 'Val Gardena', image: 'seceda', time: '3 h 20', distance: '8.9 km', ascent: '560 m', detail: 'Follow the grassy ridge above Val Gardena, with the Odle peaks just ahead.' },
  { name: 'Lago di Braies', location: 'Val Pusteria', image: 'braies', time: '1 h 15', distance: '3.6 km', ascent: '80 m', detail: 'Start at the boathouse and follow the water through the spruce forest.' },
  { name: 'Tre Cime', location: 'Lavaredo', image: 'lavaredo', time: '4 h 30', distance: '10.2 km', ascent: '420 m', detail: 'A high loop below the three peaks, with a stop at the Locatelli hut.' },
] as const

function Bookmark({ saved }: { saved: boolean }) {
  return (
    <svg viewBox="0 0 20 20" fill={saved ? 'currentColor' : 'none'} aria-hidden="true">
      <path d="M4 4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v14l-6-4.4L4 18Z" stroke="currentColor" strokeLinejoin="round" strokeWidth="1.6" />
    </svg>
  )
}

function Connection({ selection }: { selection: number }) {
  const reduce = useReducedMotion()
  const y = [22, 67.5, 113.5][selection]
  const track = { duration: reduce ? 0 : 0.2, ease: 'easeOut' } as const
  return (
    <svg className="wire" viewBox="0 0 52 134" fill="none" stroke="currentColor" aria-hidden="true">
      <motion.path
        animate={{ d: `M0 ${y} C34 ${y} 18 50 51 50` }}
        initial={{ pathLength: reduce ? 1 : 0 }}
        whileInView={{ pathLength: 1 }}
        viewport={{ once: true }}
        transition={{ d: track, pathLength: { duration: 0.45, ease: 'easeOut' } }}
        strokeLinecap="round"
      />
      <motion.circle initial={false} animate={{ cy: y }} transition={track} cx="0" r="2.15" fill="white" />
      <motion.path
        initial={{ opacity: reduce ? 1 : 0 }}
        whileInView={{ opacity: 1 }}
        viewport={{ once: true }}
        transition={{ delay: .34, duration: .11 }}
        d="m49 48 2 2-2 2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

export function Prototype() {
  const [screen, setScreen] = useState<'canvas' | 'list' | 'trail'>('canvas')
  const [selection, setSelection] = useState(0)
  const [saved, setSaved] = useState<string[]>([])
  const player = useRef<HTMLButtonElement>(null)
  const back = useRef<HTMLButtonElement>(null)
  const row = useRef<HTMLButtonElement>(null)
  const needle = useRef<HTMLImageElement>(null)
  const bearing = useSpring(0, { stiffness: 135, damping: 13 })
  const reduce = useReducedMotion()
  const trail = trails[selection]
  const favorite = saved.includes(trail.name)
  const playing = screen !== 'canvas'

  useLayoutEffect(() => {
    if (screen === 'list') row.current?.focus({ preventScroll: true })
    if (screen === 'trail') back.current?.focus({ preventScroll: true })
  }, [screen])

  function stop() {
    setScreen('canvas')
    player.current?.focus({ preventScroll: true })
  }

  function pointTo(angle: number) {
    const turns = Math.round((bearing.get() - angle) / 360)
    bearing.set(angle + 360 * turns)
  }

  function navigate(event: PointerEvent) {
    if (playing || reduce || !needle.current) return
    const box = needle.current.getBoundingClientRect()
    const dx = event.clientX - box.left - box.width / 2
    const dy = event.clientY - box.top - box.height / 2
    if (Math.hypot(dx, dy) > 6) pointTo(Math.atan2(dy, dx) * 180 / Math.PI + 45)
  }

  return (
    <section id="play" className="prototype" aria-labelledby="prototype-title" onKeyDown={(event) => {
      if (playing && event.key === 'Escape') stop()
    }}>
      <div className="feature-heading">
        <h2 id="prototype-title">{t('Try the flow before you build it.')}</h2>
        <p className="description">{t('Link frames and test transitions on the canvas or in a browser. Try it here: pick a trail, save it, then go back to the list.')}</p>
      </div>
      <div
        className="flow"
        data-playing={playing}
        onPointerMove={navigate}
        onPointerDown={navigate}
        onPointerLeave={() => pointTo(0)}
      >
        <div className="trail-map" aria-hidden="true" />
        <div className="trail-backdrop" aria-hidden="true">
          {trails.map((item, index) => (
            <img key={item.name} src={`/art/${item.image}.webp`} alt="" loading="lazy" data-active={index === selection} />
          ))}
        </div>
        <div className="flow-toolbar">
          <span><Icon name="frame" />{t('Alto · Mobile')}</span>
          <button ref={player} className="button primary" onClick={() => playing ? stop() : setScreen('list')} aria-pressed={playing}>
            <Icon name={playing ? 'stop' : 'play'} />{t(playing ? 'Stop' : 'Play prototype')}
          </button>
        </div>
        <div className="artboards">
          <div className="trail-list trail-screen" inert={screen === 'trail'}>
            <span className="device-label">01 · {t('Explore')}</span>
            <div className="phone">
              <div className="status-bar"><span>9:41</span><span /></div>
              <div className="explore-head">
                <svg viewBox="0 0 36 23" fill="currentColor" aria-hidden="true"><path d="M0 22 13 0l4 7-9 15zm12 0L25 0l11 22h-8l-4-8-5 8z" /></svg>
                Alto
                <span><Bookmark saved={saved.length > 0} />{saved.length}</span>
              </div>
              <div className="trips-title">{t('Explore trails')}</div>
              {trails.map((item, index) => (
                <button
                  key={item.name}
                  className="trail"
                  ref={index === selection ? row : undefined}
                  aria-label={saved.includes(item.name)
                    ? t('{0}, saved', `${item.name} ${item.distance} · ${item.time}`)
                    : `${item.name} ${item.distance} · ${item.time}`}
                  onPointerEnter={(event) => {
                    if (!playing && event.pointerType === 'mouse') setSelection(index)
                  }}
                  onFocus={() => { if (!playing) setSelection(index) }}
                  onClick={() => { setSelection(index); setScreen('trail') }}
                >
                  <img loading="lazy" src={`/art/${item.image}.webp`} alt="" />
                  <span><b>{item.name}</b> {item.distance} · {item.time}</span>
                  {saved.includes(item.name) ? <Bookmark saved /> : <Icon name="next" />}
                </button>
              ))}
            </div>
          </div>
          <Connection selection={selection} />
          <div className="trail-detail trail-screen" inert={screen === 'list'}>
            <span className="device-label">02 · {t('Trail details')}</span>
            <div className="phone">
              <div className="status-bar"><span>9:41</span><span /></div>
              <div className="trail-cover">
                {trails.map((item, index) => (
                  <img key={item.name} src={`/art/${item.image}.webp`} loading="lazy" alt="" data-active={index === selection} />
                ))}
              </div>
              <button ref={back} className="back-trail" aria-label={t('Back to trails')} onClick={() => setScreen('list')}>
                <Icon name="arrow" />
              </button>
              <div className="trail-title"><span>{trail.location}</span>{trail.name}</div>
              <div className="route-stats">
                <span>{t('Distance')}<b>{trail.distance}</b></span><span>{t('Ascent')}<b>{trail.ascent}</b></span><span>{t('Duration')}<b>{trail.time}</b></span>
              </div>
              <p>{t(trail.detail)}</p>
              <button
                className="save-trail"
                aria-pressed={favorite}
                onClick={() => {
                  setSaved(favorite ? saved.filter((item) => item !== trail.name) : [...saved, trail.name])
                }}
              >
                <Bookmark key={String(favorite)} saved={favorite} /> {t(favorite ? 'Trail saved' : 'Save trail')}
              </button>
            </div>
          </div>
        </div>
        <div className="compass" aria-hidden="true">
          <img src="/art/stickers/compass-base.webp" loading="lazy" alt="" />
          <motion.img ref={needle} style={{ rotate: bearing }} src="/art/stickers/compass-needle.webp" loading="lazy" alt="" />
        </div>
      </div>
    </section>
  )
}
