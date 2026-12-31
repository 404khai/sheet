import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { animate, motion, useMotionValue, useReducedMotion, useTransform, type MotionValue } from 'motion/react'
import { SourceCode } from './code'
import { CopyButton } from './copy-button'
import { t } from './i18n'
import { Icon, type IconName } from './icons'
import { AgentMark, PresenceMark, type Agent } from './marks'
import { Picker } from './picker'
import { playSound, scrubSound } from './sounds'
import type { Scene } from './showcase'
import { isChristmasWeek } from './theme'

type PanelProps = {
  scene: Scene
  select: (scene: Scene) => void
  agent: Agent
}

const covers = ['Summer', 'Autumn', 'Winter'] as const
const tabs = [
  ['Design', 'sliders', 'Design'], ['Review', 'comment', 'Comments'],
  ['History', 'history', 'History'], ['Export', 'code', 'Export'],
] as const
const typography = [
  { family: 'Geist Serif', weight: 'Regular', size: 187, font: '400 13cqw/1.18 Geist Serif, serif' },
  { family: 'Satoshi', weight: 'Medium', size: 187, font: '500 13cqw/1.18 Satoshi, sans-serif' },
  { family: 'Geist Mono', weight: 'Medium', size: 158, font: '500 11cqw/1.18 Geist Mono, monospace' },
] as const
const families = typography.map(({ family }) => family)

type TitleStyle = { font: string; color: string; text: string }
const defaultTitle = 'Dolomites'
const zoomSteps = [38, 46, 54, 60]
const fit = zoomSteps.indexOf(54)

function titleFont(index: number, text: string) {
  const { font, size } = typography[index]
  if (!text || text === defaultTitle) return font
  // The text box in the example is 800px wide on a 1440px artboard.
  const pen = document.createElement('canvas').getContext('2d')
  if (!pen) return font
  pen.font = font.replace(/\d+cqw/, '100px')
  const width = pen.measureText(text).width - 5.5 * text.length
  const pixels = Math.min(size, 780 * 100 / Math.max(1, width))
  return font.replace(/\d+cqw/, (pixels / 14.4).toFixed(2) + 'cqw')
}

const layers: [IconName, string, number][] = [
  ['hash', 'Desktop', 0], ['group', 'Navigation', 1], ['component', 'Logo', 2],
  ['group', 'Menu', 2], ['group', 'Hero', 1], ['type', 'Dolomites', 2],
  ['image', 'Landscape', 2], ['group', 'Controls', 1], ['type', 'Season', 2],
  ['component', 'Arrows', 2],
]

function CanvasHeader({ scene, select, agent, zoom, setZoom }: PanelProps & { zoom: number; setZoom: (step: number) => void }) {
  const playing = scene === 'Play'
  return (
    <div className="canvas-header">
      <span className="file-tab raised" aria-hidden="true">Alpine Journal <Icon name="down" /></span>
      <button data-ruido={playing ? 'off' : 'start'} className="preview-action raised" onClick={() => select(playing ? 'Design' : 'Play')}>
        <Icon name={playing ? 'stop' : 'play'} />{t(playing ? 'Stop' : 'Play')}
      </button>
      <div className="participants raised" aria-hidden="true">
        <PresenceMark name={agent === 'Codex' ? 'Claude Code' : 'Codex'} />
        <PresenceMark name={agent} />
      </div>
      <div className="zoom raised">
        <button data-ruido="notch" data-ruido-pitch="-3" aria-label={t('Zoom out')} disabled={zoom === 0} onClick={() => setZoom(zoom - 1)}><Icon name="minus" /></button>
        <button data-ruido="snap" title={t('Reset view')} aria-label={`${zoomSteps[zoom]}% · ${t('Reset view')}`} onClick={() => setZoom(fit)}>{zoomSteps[zoom]}%</button>
        <button data-ruido="notch" data-ruido-pitch="3" aria-label={t('Zoom in')} disabled={zoom === zoomSteps.length - 1} onClick={() => setZoom(zoom + 1)}><Icon name="plus" /></button>
      </div>
    </div>
  )
}

function Inspector({ scene, select, children }: Pick<PanelProps, 'scene' | 'select'> & { children: ReactNode }) {
  const [open, setOpen] = useState(true)
  return (
    <div className="inspector panel" data-open={open}>
      <div className="inspector-tabs">
        {tabs.map(([tab, icon, label]) => (
          <button key={tab} data-ruido={scene === tab ? undefined : 'select'} aria-label={t(label)} title={t(label)} aria-pressed={scene === tab} onClick={() => select(tab)}>
            <Icon name={icon} />{scene === tab && t(label)}
          </button>
        ))}
        <button data-ruido={open ? 'close' : 'open'} className="inspector-toggle raised" aria-label={t('Inspector')} aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon name="sidebar" />
        </button>
      </div>
      {children}
    </div>
  )
}

function Layers({ scene, text }: { scene: Scene; text: string }) {
  return (
    <div className="layers-panel panel" aria-hidden="true">
      <div className="panel-home"><Icon name="home" /></div>
      <div className="tools-strip">
        <span className="raised"><Icon name="layers" /> {t('Layers')}</span>
        <Icon name="images" />
        <Icon name="shapes" />
        <Icon name="sparkles" />
      </div>
      <div className="page-row">
        <Icon name="file" />{t('Page 1')}<Icon name="next" />
        <span><Icon name="down" /><Icon name="down" /></span>
        <Icon name="search" />
      </div>
      <div className="layer-list">
        {layers.map(([icon, label, level]) => (
          <div
            key={label}
            className="layer-row"
            data-child={level}
            data-selected={label === (scene === 'Design' ? 'Dolomites' : scene === 'Review' ? 'Landscape' : 'Desktop')}
          >
            <Icon name={icon} />
            {label === defaultTitle ? text : label}
          </div>
        ))}
      </div>
      <div className="components-list">
        <h4><Icon name="down" />{t('Components')}<Icon name="plus" /></h4>
        <span><Icon name="component" />Logo</span>
        <span><Icon name="component" />Arrows</span>
      </div>
      <div className="layers-footer">
        <span className="raised">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.35" strokeLinecap="round" strokeLinejoin="round">
            <path d="M12 14.5V2.2m-4.2 4.2L12 2.2l4.2 4.2M7 9.7H6a2.5 2.5 0 0 0-2.5 2.5v7A2.5 2.5 0 0 0 6 21.7h12a2.5 2.5 0 0 0 2.5-2.5v-7A2.5 2.5 0 0 0 18 9.7h-1" />
          </svg>
          {t('Share')}
        </span>
        <span><Icon name="check" /> {t('Committed')}</span>
      </div>
    </div>
  )
}

function Toolbar() {
  return (
    <div className="canvas-tools" aria-hidden="true">
      <div className="dock raised">
        <span><Icon name="cursor" /></span>
        <Icon name="hand" />
        <i />
        <Icon name="hash" />
        <Icon name="square" />
        <Icon name="pen" />
        <Icon name="type" />
        <i />
        <Icon name="comment" />
      </div>
    </div>
  )
}

function Properties({ x, y, font, color, text, changeText, changeFont, changeColor }: {
  text: string
  changeText: (value: string) => void
  x: MotionValue<number>
  y: MotionValue<number>
  font: number
  color: string
  changeFont: (index: number) => void
  changeColor: (color: string) => void
}) {
  const left = useTransform(x, (v) => Math.round(320 + v * 14.4))
  const top = useTransform(y, (v) => Math.round(324 + v * 9))
  const indicator = useTransform(x, [-20, 20], ['0%', '200%'])
  const reduce = useReducedMotion()
  const face = typography[font]
  return (
    <div className="properties" role="group" aria-label={t('Title properties')}>
      <div className="layer-info" aria-hidden="true">
        <span>Desktop <Icon name="next" /> Hero <Icon name="next" /></span>
        <h4><Icon name="type" /> <span>{text}</span> <code>{t('Text')}</code></h4>
      </div>
      <div aria-hidden="true">
        <h4>{t('Layout')}
          <span className="layout-icons">
            <Icon name="alignStart" /><Icon name="alignHorizontal" /><Icon name="alignEnd" />
            <Icon name="alignTop" /><Icon name="alignVertical" /><Icon name="alignBottom" />
          </span>
        </h4>
        <div className="control-pair position-fields">
          <span><i>X</i> <motion.span>{left}</motion.span></span>
          <span><i>Y</i> <motion.span>{top}</motion.span></span>
          <span><Icon name="rotate" /> 0°</span>
        </div>
        <div className="control-pair">
          <span><i>W</i> 800</span><span><i>H</i> 252</span>
        </div>
      </div>
      <div aria-hidden="true">
        <h4>{t('Opacity')} <code>100%</code></h4>
        <div className="opacity-track" />
      </div>
      <div>
        <strong className="panel-heading">{t('Fill')} <Icon name="sliders" /></strong>
        <label className="color-control">
          <b style={{ backgroundColor: color }} />
          <span className="control"><i>#</i>{color.slice(1).toUpperCase()}</span>
          <span className="control"><i>%</i>100</span>
          <input data-ruido="paint" type="color" aria-label={t('Title color')} value={color} onChange={(event) => changeColor(event.target.value)} />
        </label>
        <span className="style-source" aria-hidden="true"><Icon name="info" />{t('Inline')}<Icon name="next" /></span>
      </div>
      <div>
        <strong className="panel-heading">{t('Text')}</strong>
        <input className="control cover-text" aria-label={t('Edit title')} value={text} maxLength={18}
          onFocus={event => event.currentTarget.select()}
          onChange={event => changeText(event.target.value)}
          onBlur={() => changeText(text.trim() || defaultTitle)}
          onKeyDown={event => { if (event.key === 'Enter') event.currentTarget.blur() }} />
        <Picker
          className="control family"
          label={t('Title font')}
          value={face.family}
          options={families}
          onChange={(family) => changeFont(families.indexOf(family))}
        />
        <span className="style-source" aria-hidden="true"><Icon name="info" />{t('Family · Inline')}<Icon name="next" /></span>
        <div className="control-pair font-fields" aria-hidden="true">
          <span>{t(face.weight)} {font === 0 ? 400 : 500} <Icon name="down" /></span><span><i>Sz</i> {face.size}</span>
        </div>
        <div className="control-pair" aria-hidden="true">
          <span><i>Lh</i> 1.18</span><span><i>Ls</i> {Math.round(-0.055 * face.size)}</span>
        </div>
        <div className="text-align">
          <motion.span className="position-indicator" style={{ x: indicator }} />
          {(['alignLeft', 'alignCenter', 'alignRight'] as const).map((icon, index) => (
            <button
              key={icon}
              aria-label={t(`Position title ${(['left', 'center', 'right'] as const)[index]}`)}
              onClick={() => {
                playSound('snap', (index - 1) * 2)
                const value = (index - 1) * 20
                if (reduce) x.jump(value)
                else animate(x, value, { type: 'spring', duration: 0.32, bounce: 0.06 })
              }}
            >
              <Icon name={icon} />
            </button>
          ))}
        </div>
      </div>
      <h4 aria-hidden="true">{t('Shadow')} <Icon name="plus" /></h4>
      <h4 aria-hidden="true">{t('Effects')} <Icon name="plus" /></h4>
    </div>
  )
}

function Discussion({ agent, onApply }: { agent: Agent; onApply: () => void }) {
  return (
    <div className="discussion">
      <strong className="panel-heading">{t('Comments')} <span>1</span></strong>
      <div className="thread">
        <b>1 · Landscape</b>
        <strong>{t('You')}</strong>
        <p>{t('Could we try the winter illustration?')}</p>
        <strong><AgentMark name={agent} /> {agent}</strong>
        <p>{t('I changed the cover. Slide across to compare.')}</p>
        <img src="/art/journal/winter.webp" alt={t('Winter cover')} />
        <button className="mini-primary" data-ruido="success" onClick={onApply}>{t('Resolve')}</button>
      </div>
    </div>
  )
}

function History({ cover, change }: { cover: number; change: (index: number) => void }) {
  return (
    <div className="versions">
      <strong className="panel-heading">{t('History')}</strong>
      {covers.map((label, index) => (
        <button key={label} data-ruido={index === cover ? undefined : 'turn'} aria-pressed={index === cover} onClick={() => change(index)}>
          <Icon name="history" />
          {t(`${label} cover`)}
          <img src={`/art/journal/${label.toLowerCase()}.webp`} alt="" />
        </button>
      ))}
    </div>
  )
}

function Export({ cover, x, y, title }: { cover: number; x: number; y: number; title: TitleStyle }) {
  const [react, setReact] = useState(true)
  const src = `${window.location.origin}/art/journal/${covers[cover].toLowerCase()}.webp`
  const offset = `translate(${x.toFixed(1)}%, ${y.toFixed(1)}%)`
  const escaped = title.text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  const snippet = react
    ? `export function Cover() {
  return (
    <section style={{
      background: 'center / cover url(${src})',
      aspectRatio: '16 / 10',
      containerType: 'inline-size'
    }}>
      <h1 style={{
        margin: 0,
        width: '100%',
        height: '100%',
        display: 'grid',
        placeItems: 'center',
        boxSizing: 'border-box',
        paddingBottom: '1.5cqw',
        letterSpacing: '-0.055em',
        font: '${title.font}',
        color: '${title.color}',
        transform: '${offset}'
      }}>{${JSON.stringify(title.text)}}</h1>
    </section>
  )
}`
    : `<section style="
  background: center / cover url(${src});
  aspect-ratio: 16 / 10;
  container-type: inline-size;
">
  <h1 style="
    display: grid;
    place-items: center;
    margin: 0;
    height: 100%;
    box-sizing: border-box;
    padding-bottom: 1.5cqw;
    letter-spacing: -0.055em;
    color: ${title.color};
    font: ${title.font};
    transform: ${offset};
  ">${escaped}</h1>
</section>`

  return (
    <div className="export-panel">
      <strong className="panel-heading">{t('Export cover')}</strong>
      <div className="export-tabs">
        <button data-ruido={react ? undefined : 'select'} aria-pressed={react} onClick={() => setReact(true)}>React</button>
        <button data-ruido={react ? 'select' : undefined} aria-pressed={!react} onClick={() => setReact(false)}>HTML</button>
      </div>
      <SourceCode key={String(react)} text={snippet} numbered />
      <CopyButton key={snippet} text={snippet} label={t(react ? 'Copy React' : 'Copy HTML')} />
    </div>
  )
}

function Compare({ playing, stop }: { playing: boolean; stop: () => void }) {
  const progress = useMotionValue(50)
  const clip = useTransform(progress, (value) => `inset(0 0 0 ${value}%)`)
  const translate = useTransform(progress, (value) => `${value}%`)
  const control = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (!playing) return
    const tour = animate(progress, [95, 24, 68, 38], { duration: 4.2, ease: 'easeInOut' })
    const unbind = progress.on('change', (value) => {
      if (control.current) control.current.value = String(value)
    })
    return () => {
      tour.stop()
      unbind()
    }
  }, [playing, progress])

  return (
    <>
      <motion.img className="landscape" src="/art/journal/winter.webp" style={{ clipPath: clip }} alt="" />
      <motion.div aria-hidden="true" className="divider" style={{ x: translate }}>
        <span><Icon name="next" /><Icon name="next" /></span>
      </motion.div>
      <input
        ref={control}
        aria-label={t('Compare summer and winter covers')}
        type="range"
        min="0"
        max="100"
        step="0.1"
        defaultValue="50"
        onInput={scrubSound}
        onPointerDown={stop}
        onChange={(event) => {
          stop()
          progress.set(event.currentTarget.valueAsNumber)
        }}
      />
    </>
  )
}

function LandingTitle({ x, y, active, stop, title, changeText }: {
  changeText: (text: string) => void
  x: MotionValue<number>
  y: MotionValue<number>
  active: boolean
  stop: () => void
  title: TitleStyle
}) {
  const reduce = useReducedMotion()
  const [original, edit] = useState<string>()
  const grab = useRef<{ id: number; dx: number; dy: number; w: number; h: number; moved: boolean } | null>(null)
  const left = useTransform(x, (v) => `${v}%`)
  const top = useTransform(y, (v) => `${v}%`)
  const guideX = useTransform(x, (v) => Math.abs(v) < 2 ? 1 : 0)
  const guideY = useTransform(y, (v) => Math.abs(v) < 2 ? 1 : 0)

  function finish() {
    if (!grab.current) return
    grab.current = null
    for (const [axis, edge] of [[x, 20], [y, 22]] as const) {
      const next = Math.abs(axis.get()) < 2 ? 0 : Math.max(-edge, Math.min(edge, axis.get()))
      if (reduce) axis.jump(next)
      else if (next !== axis.get()) {
        animate(axis, next, { type: 'spring', damping: 27, stiffness: 430, velocity: axis.getVelocity() })
      }
    }
  }

  function move(event: KeyboardEvent) {
    const step = event.shiftKey ? 5 : 1
    switch (event.key) {
      case 'F2': edit(title.text); break
      case 'ArrowLeft': x.jump(Math.max(-20, x.get() - step)); break
      case 'ArrowRight': x.jump(Math.min(20, x.get() + step)); break
      case 'ArrowUp': y.jump(Math.max(-22, y.get() - step)); break
      case 'ArrowDown': y.jump(Math.min(22, y.get() + step)); break
      case 'Home': case 'Enter': case ' ': x.jump(0); y.jump(0); break
      default: return
    }
    event.preventDefault()
    playSound(event.key.startsWith('Arrow') ? 'notch' : 'snap')
    stop()
  }

  return (
    <>
      {active && (
        <div className="snap-guides" aria-hidden="true">
          <motion.i style={{ opacity: guideX }} />
          <motion.i style={{ opacity: guideY }} />
        </div>
      )}
      <motion.div className="title-position" style={{ x: left, y: top }}>
        {active && original !== undefined ? (
          <input autoFocus className="design-title" aria-label={t('Edit title')}
            value={title.text} maxLength={18} spellCheck={false}
            style={{ font: title.font, color: title.color }}
            onFocus={event => event.currentTarget.select()}
            onChange={event => changeText(event.target.value)}
            onBlur={() => {
              changeText(title.text.trim() || defaultTitle)
              edit(undefined)
            }}
            onKeyDown={event => {
              if (event.key === 'Enter') event.currentTarget.blur()
              if (event.key === 'Escape') {
                event.stopPropagation()
                changeText(original)
                edit(undefined)
              }
            }}
          />
        ) : <button
          disabled={!active}
          aria-description={t('Drag or use arrow keys to move. Enter to center. F2 to edit.')}
          className="design-title"
          style={{ font: title.font, color: title.color }}
          onDoubleClick={() => edit(title.text)}
          onKeyDown={move}
          onPointerDown={(event) => {
            if (!event.isPrimary || event.button !== 0 || grab.current) return
            const target = event.currentTarget
            if (!target.parentElement) return
            const box = target.parentElement.getBoundingClientRect()
            target.setPointerCapture(event.pointerId)
            stop()
            x.stop()
            y.stop()
            grab.current = {
              id: event.pointerId, w: box.width, h: box.height, moved: false,
              dx: event.clientX - x.get() * box.width / 100, dy: event.clientY - y.get() * box.height / 100,
            }
          }}
          onPointerMove={(event) => {
            const start = grab.current
            if (!start || event.pointerId !== start.id) return
            if (!start.moved && (event.movementX || event.movementY)) {
              start.moved = true
              playSound('lift')
            }
            const damp = (n: number, edge: number) => Math.sign(n) * (Math.abs(n) < edge ? Math.abs(n) : edge + 3 * Math.tanh((Math.abs(n) - edge) / 15))
            x.set(damp((event.clientX - start.dx) * 100 / start.w, 20))
            y.set(damp((event.clientY - start.dy) * 100 / start.h, 22))
          }}
          onPointerUp={event => {
            if (grab.current?.id === event.pointerId && grab.current.moved) playSound('snap')
          }}
          onLostPointerCapture={finish}
        >
          {title.text}
          {active && (
            <span className="selection" aria-hidden="true">
              <i /><i /><i /><i />
              <span>800 × 252</span>
            </span>
          )}
        </button>}
      </motion.div>
    </>
  )
}

export function Editor({ scene, select, playing, agent }: PanelProps & { playing: boolean }) {
  const [layersOpen, setLayersOpen] = useState(true)
  const [cover, setCover] = useState(() => isChristmasWeek() ? covers.indexOf('Winter') : 0)
  const [font, setFont] = useState(0)
  const [color, setColor] = useState('#fff9ec')
  const [text, setText] = useState(defaultTitle)
  const [zoom, setZoom] = useState(fit)
  const face = useMemo(() => titleFont(font, text), [font, text])
  const title = { font: face, color, text }
  const reduce = useReducedMotion()
  const x = useMotionValue(0)
  const y = useMotionValue(0)
  const designing = scene === 'Design'
  const comparing = scene === 'Review'
  const showSlides = scene === 'Play' || scene === 'History' || designing
  const current = comparing ? 0 : cover

  useEffect(() => {
    if (!playing) return
    if (scene === 'History') setCover(2)
    if (scene === 'Design') {
      setCover(0)
      const move = animate(y, [y.get(), -11, -11, 0], { duration: 3.5, ease: 'easeInOut', delay: 0.65 })
      const center = animate(x, 0, { duration: 0.4 })
      return () => { move.stop(); center.stop() }
    }
    if (scene === 'Play') {
      const a = window.setTimeout(() => setCover(1), 850)
      const b = window.setTimeout(() => setCover(0), 2700)
      return () => { window.clearTimeout(a); window.clearTimeout(b) }
    }
  }, [scene, playing, x, y])

  function step(delta: number) {
    select(scene)
    setCover((previous) => (previous + delta + covers.length) % covers.length)
  }

  return (
    <div className="editor-shell" data-nosnippet="">
      <div
        className="editor"
        data-scene={scene}
        data-running={playing}
        onPointerDownCapture={() => { if (playing) select(scene) }}
        onFocusCapture={() => { if (playing) select(scene) }}
      >
        <div className="window-controls">
          <span className="lights raised" aria-hidden="true"><i /><i /><i /></span>
          <button data-ruido={layersOpen ? 'close' : 'open'} className="raised" aria-label={t('Layers')} aria-expanded={layersOpen} onClick={() => setLayersOpen(!layersOpen)}>
            <Icon name="sidebar" />
          </button>
        </div>
        {layersOpen && <Layers scene={scene} text={text} />}
        <div className="canvas">
          <CanvasHeader scene={scene} select={select} agent={agent} zoom={zoom} setZoom={setZoom} />
          <div className="artboard" style={{ scale: scene === 'Play' ? 1 : zoomSteps[zoom] / zoomSteps[fit] }}>
            <div className="art-label" aria-hidden="true">Desktop</div>
            <motion.div
              className="cover"
              layout={!reduce}
              layoutDependency={scene === 'Play'}
              transition={{ layout: { duration: 0.28, ease: [0.2, 0.8, 0.25, 1] } }}
            >
              {covers.map((name, index) => (
                <img
                  key={name}
                  className="landscape"
                  data-visible={index === current}
                  src={`/art/journal/${name.toLowerCase()}.webp`}
                  fetchPriority={index ? 'low' : 'high'}
                  alt={index === current ? t(`${name} in the Italian Dolomites`) : ''}
                />
              ))}
              {comparing && <Compare playing={playing} stop={() => select(scene)} />}
              <div className="alpine-nav" aria-hidden="true">
                <span>
                  <svg viewBox="0 0 36 23" fill="currentColor">
                    <path d="M0 22 13 0l4 7-9 15zm12 0L25 0l11 22h-8l-4-8-5 8z" />
                  </svg>
                  Alto
                </span>
                <span>Destinations</span><span>Journal</span><span>About</span>
              </div>
              <LandingTitle changeText={setText} x={x} y={y} active={designing} title={title} stop={() => select(scene)} />
              {designing && (
                <div className="agent-cursor" aria-hidden="true">
                  <span>{agent === 'Claude Code' ? 'Claude' : agent === 'GitHub Copilot' ? 'Copilot' : agent}</span>
                  <small>{t('Editing text')}</small>
                </div>
              )}
              {showSlides && (
                <div className="season">
                  <span aria-hidden="true">0{current + 1}<i />03</span>
                  <button data-ruido="turn" data-ruido-pitch="-1" aria-label={t('Previous season')} onClick={() => step(-1)}><Icon name="arrow" /></button>
                  <button data-ruido="turn" data-ruido-pitch="1" aria-label={t('Next season')} onClick={() => step(1)}><Icon name="arrow" /></button>
                </div>
              )}
            </motion.div>
          </div>
          <Toolbar />
        </div>
        <Inspector key={scene} scene={scene} select={select}>
          {designing && <Properties text={text} changeText={setText} x={x} y={y} font={font} color={color} changeFont={setFont} changeColor={setColor} />}
          {comparing && <Discussion agent={agent} onApply={() => { setCover(2); select('Design') }} />}
          {scene === 'History' && <History cover={cover} change={(n) => { select(scene); setCover(n) }} />}
          {scene === 'Export' && <Export cover={cover} x={x.get()} y={y.get()} title={title} />}
        </Inspector>
      </div>
    </div>
  )
}
