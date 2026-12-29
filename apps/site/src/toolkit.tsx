import { useEffect, useRef, useState, type CSSProperties } from 'react'
import { useInView } from 'motion/react'
import { t } from './i18n'
import { scrubSound } from './sounds'
import { Icon } from './icons'
import { usePaused } from './playback'
import './toolkit.css'

function LayoutDemo() {
  const [width, setWidth] = useState(79)
  return (
    <div className="tool-sample layout-sample">
      <div className="layout-track" style={{ '--percent': `${width}%` } as CSSProperties}>
        <div className="layout-frame" aria-hidden="true">
          <div className="layout-size">{width * 4} px</div>
          <div className="tiles">
            {['sun', 'flower', 'shape', 'orbit', 'arch', 'moon'].map(name => (
              <span className={`tile tile-${name}`} key={name}><i /></span>
            ))}
          </div>
          <span className="handles"><i /><i /><i /><i /></span>
          <span className="resize-tab" />
        </div>
        <input onInput={scrubSound} type="range" min="38" max="100" step="1" value={width}
          aria-label={t('Resize the grid')} aria-valuetext={t('{0} pixels', width * 4)}
          onChange={event => setWidth(event.target.valueAsNumber)} />
      </div>
    </div>
  )
}

const palettes = [
  ['#5430bd', '#ff6a8c', '#ffc64c', '#ff542e'],
  ['#16266d', '#72f1ed', '#387aff', '#efe4ff'],
  ['#083f41', '#8ee496', '#01a870', '#ffef83'],
]
const names = ['Sunset', 'Ocean', 'Meadow'] as const
type Swirl = ReturnType<typeof import('./swirl').mountSwirl>

function ShaderDemo() {
  const element = useRef<HTMLDivElement>(null)
  const near = useInView(element, { once: true, margin: '200px' })
  const [active, setActive] = useState(0)
  const [paused, setPaused] = usePaused()
  const [shader, setShader] = useState<Swirl>()
  const colors = palettes[active]

  useEffect(() => {
    const target = element.current
    if (!near || !target) return
    let cancelled = false
    let instance: Swirl | undefined
    import('./swirl').then(({ mountSwirl }) => {
      if (cancelled) return
      instance = mountSwirl(target)
      setShader(instance)
    }).catch(() => {
      // The palettes also work on the CSS fallback when WebGL is unavailable.
      if (!cancelled) target.replaceChildren()
    })
    return () => {
      cancelled = true
      instance?.dispose()
    }
  }, [near])
  useEffect(() => { shader?.setColors(colors) }, [shader, colors])
  useEffect(() => { shader?.setMoving(!paused) }, [shader, paused])

  return (
    <div className="tool-sample shader-sample">
      <div aria-hidden="true" ref={element} className="ink" style={{ background: `conic-gradient(${colors.join(',')}, ${colors[0]})` }} />
      <div className="sample-bar" role="group" aria-label={t('Shader palette')}>
        {palettes.map((palette, index) => (
          <button key={index} data-ruido={active === index ? undefined : 'paint'} data-ruido-pitch={index * 2 - 2} onClick={() => setActive(index)} aria-label={t(names[index])} aria-pressed={index === active}>
            <span style={{ background: `linear-gradient(135deg, ${palette.join(',')})` }} />
          </button>
        ))}
        {shader && <button data-ruido={paused ? 'on' : 'off'} className="swirl-play" onClick={() => setPaused(!paused)} aria-label={t(paused ? 'Animate shader' : 'Pause shader')}>
          {paused ? <Icon name="play" /> : <span className="pause-bars" />}
        </button>}
      </div>
    </div>
  )
}

const icons = ['Butterfly', 'Planet', 'CloudSun', 'Flower', 'SmileySticker', 'Mountains', 'StarFour', 'Rainbow', 'Cactus']
const weights = ['Regular', 'Fill', 'Duotone'] as const

function IconDemo() {
  const [weight, setWeight] = useState<typeof weights[number]>('Duotone')
  return (
    <div className="tool-sample icon-sample">
      <div className="icon-grid" aria-hidden="true">
        {icons.map((icon, index) => (
          <svg key={icon + weight} viewBox="0 0 256 256" style={{ animationDelay: `${index * 24}ms` }}>
            <use href={`/art/phosphor.svg#${icon}-${weight.toLowerCase()}`} />
          </svg>
        ))}
      </div>
      <div className="sample-bar" role="group" aria-label={t('Icon style')}>
        {weights.map(name => <button key={name} data-ruido={name === weight ? undefined : 'select'} aria-pressed={name === weight} onClick={() => setWeight(name)}>{t(name)}</button>)}
      </div>
    </div>
  )
}

export function Toolkit() {
  return (
    <section id="tools" className="toolkit" aria-label={t('Design tools')}>
      <div>
        <LayoutDemo />
        <h2>{t('Responsive layouts')}</h2>
        <p>{t('Every layer is a web element. Drag the handle to see how CSS grid reflows as the frame shrinks.')}</p>
      </div>
      <div>
        <ShaderDemo />
        <h2>{t('30 live shaders')}</h2>
        <p>{t('Add a Paper shader to any design. Try a new palette on this swirl, then tune the motion in Sheet.')}</p>
      </div>
      <div>
        <IconDemo />
        <h2>{t('10,000+ editable icons')}</h2>
        <p>{t('Search Hugeicons, Lucide, and Phosphor. Switch styles here or edit the SVG on your canvas.')}</p>
      </div>
    </section>
  )
}
