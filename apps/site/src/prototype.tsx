import { useReducedMotion } from './playback'
import { useLayoutEffect, useRef, useState, type PointerEvent } from 'react'
import { motion, useSpring } from 'motion/react'
import { rich, t } from './i18n'
import { REPO } from './download'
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

function WorkflowNotes() {
  const guide = `${REPO}/blob/main/docs/workflows.md`
  return (
    <div className="workflow-notes">
      <a href={`${guide}#component-libraries`}>
        <svg viewBox="0 0 64 58" aria-hidden="true">
          <g transform="rotate(-8 32 29)" fill="#b397fb">
            <path d="M31 55 17 42 31 30 45 42Z" />
            <path d="M3 28 17 16 30 28 17 41ZM33 28 47 16 60 28 47 41Z" />
            <path className="diamond" fill="#ffcc5d" d="M17 14 31 2 45 14 31 26Z" />
          </g>
        </svg>
        <h3>{t('Components and variables')}</h3>
        <p>{t('Reuse a shadcn/ui component or your own JSX. Switch the palette above to change both screens at once.')}</p>
      </a>
      <a href={`${guide}#motion-inspector`}>
        <svg viewBox="0 0 64 58" fill="none" aria-hidden="true">
          <path d="M6 45C23 43 23 14 56 15" />
          <path d="M5 45 25 43M56 15 38 7" strokeWidth="1.5" />
          <path d="M3 41h7v7H3zM52 11h7v7h-7z" fill="#ffcb5c" />
          <circle cx="25" cy="43" r="3" fill="#fffdf5" />
          <circle cx="38" cy="7" r="3" fill="#fffdf5" />
          <circle className="timing-ball" cx="0" cy="0" r="8" fill="#ff704d" />
        </svg>
        <h3>{t('Motion and states')}</h3>
        <p>{t('Set hover states, adjust easing, or save a CSS keyframe animation to use again.')}</p>
      </a>
      <a href={`${guide}#open-sheet-in-a-browser`}>
        <svg viewBox="0 0 64 58" aria-hidden="true">
          <g className="web-window" transform="rotate(6 32 29)">
            <rect x="4" y="7" width="56" height="43" rx="7" fill="#89caff" />
            <path d="M4 19h56M11 13h1m5 0h1m5 0h1" />
            <path d="m19 39 8-7 6 3 8-7 6 10" fill="none" />
            <circle cx="24" cy="27" r="3" fill="#ffdf53" />
          </g>
        </svg>
        <h3>{t('Browser editing and sharing')}</h3>
        <p>{t('Pair a trusted browser with a one-time code, or send a live, view-only link to a single design.')}</p>
      </a>
    </div>
  )
}

export function Prototype() {
  const [screen, setScreen] = useState<'canvas' | 'list' | 'trail'>('canvas')
  const [frames, setFrames] = useState(true)
  const [night, setNight] = useState(false)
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
        <h2 className="section-title" id="prototype-title">{rich('From frames to <em>flow.</em>', { em: text => <em>{text}</em> })}</h2>
        <p className="description">{t('Test transitions and controls right on the canvas. Pick a trail, save it, and go back to see your bookmark.')}</p>
      </div>
      <div
        className="flow"
        data-playing={playing}
        data-frames={frames}
        data-night={night}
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
          <button role="switch" className="frame-toggle" data-ruido={frames ? 'off' : 'on'} aria-label={t('Device frames')} aria-checked={frames} onClick={() => setFrames(!frames)}>
            <span className="switch" /><span>{t('Device frames')}</span><Icon name="frame" />
          </button>
          <button className="palette-mode" data-ruido={night ? 'day' : 'night'} aria-label={t(night ? 'Use the day palette' : 'Use the night palette')}
            title={t(night ? 'Use the day palette' : 'Use the night palette')} onClick={() => setNight(!night)}>
            <Icon name="sun" /><Icon name="moon" />
          </button>
          <button ref={player} data-ruido={playing ? 'off' : 'start'} className="button primary" onClick={() => playing ? stop() : setScreen('list')} aria-pressed={playing}>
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
                  data-ruido="open"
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
              <button ref={back} data-ruido="close" className="back-trail" aria-label={t('Back to trails')} onClick={() => setScreen('list')}>
                <Icon name="arrow" />
              </button>
              <div className="trail-title"><span>{trail.location}</span>{trail.name}</div>
              <div className="route-stats">
                <span>{t('Distance')}<b>{trail.distance}</b></span><span>{t('Ascent')}<b>{trail.ascent}</b></span><span>{t('Duration')}<b>{trail.time}</b></span>
              </div>
              <p>{t(trail.detail)}</p>
              <button
                className="save-trail"
                data-ruido={favorite ? 'off' : 'success'}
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
      <WorkflowNotes />
    </section>
  )
}
