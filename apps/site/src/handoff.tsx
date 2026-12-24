import { useLayoutEffect, useRef, useState } from 'react'
import { CopyButton } from './copy-button'
import { rich, t } from './i18n'
import { Icon } from './icons'
import './handoff.css'

const fills = {
  Ink: '#161a1a',
  Cobalt: '#1447e6',
  Pine: '#005f5a',
  Clay: '#b33f12',
}

function snippet(react: boolean, tailwind: boolean, label: string, styles: Record<string, string>) {
  const css = Object.entries(styles)
  const text = label.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  const classes = [
    `bg-[${styles.backgroundColor}] text-[${styles.color}] border-0`,
    `[background-image:${styles.backgroundImage.replaceAll(' ', '_')}]`,
    `shadow-[${styles.boxShadow.replaceAll(' ', '_')}]`,
    `rounded-[${styles.borderRadius}] px-[24px] py-[12px]`,
    'font-[family-name:Satoshi,sans-serif]',
    'font-medium text-[16px] leading-[24px]',
  ]
  if (react) {
    const props = tailwind
      ? `className="\n      ${classes.join('\n      ')}\n    "`
      : `style={{\n${css.map(([key, value]) => `      ${key}: '${value}',`).join('\n')}\n    }}`
    return `export function SaveButton() {
  return (
    <button type="button" ${props}>
      ${/[{}]/.test(label) ? `{${JSON.stringify(label)}}` : text}
    </button>
  )
}`
  }
  const props = tailwind
    ? `class="\n  ${classes.join('\n  ')}\n"`
    : `style="\n${css.map(([key, value]) => `  ${key.replace(/[A-Z]/g, (s) => `-${s.toLowerCase()}`)}: ${value};`).join('\n')}\n"`
  return `<button type="button" ${props}>\n  ${text}\n</button>`
}

function Code({ text }: { text: string }) {
  const tokens = text.split(/('[^']*'|"(?:\\.|[^"\\])*"|<\/?button|export|function|return|style|className|class|type)/g)
  return (
    <pre><code>{tokens.map((part, i) => (
      <span key={i} data-token={i % 2 ? /^['"]/.test(part) ? 'value' : 'keyword' : undefined}>{part}</span>
    ))}</code></pre>
  )
}

export function Handoff() {
  const [color, setColor] = useState(fills.Cobalt)
  const [radius, setRadius] = useState(10)
  const [edited, setLabel] = useState<string>()
  const label = edited ?? t('Save trail')
  const [react, setReact] = useState(true)
  const [tailwind, setTailwind] = useState(false)
  const layer = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const sample = layer.current
    const canvas = sample?.parentElement
    if (!sample || !canvas) return
    const fit = () => {
      const width = canvas.clientWidth
      sample.style.scale = String(Math.min(2.25, width / 188, (width - 48) / sample.offsetWidth))
    }
    const observer = new ResizeObserver(fit)
    observer.observe(canvas)
    observer.observe(sample)
    fit()
    return () => observer.disconnect()
  }, [])

  const styles = {
    backgroundColor: color,
    backgroundImage: 'linear-gradient(#fff4, #fff0 68%, #0001)',
    boxShadow: 'inset 0 1px #fff5, inset 0 -1px #0002, 0 0 0 1px #0003, 0 2px 3px #0002',
    color: '#e5e5e5',
    font: '500 16px/24px Satoshi, sans-serif',
    padding: '12px 24px',
    border: 'none',
    borderRadius: `${radius}px`,
  }
  const text = snippet(react, tailwind, label, styles)

  return (
    <section className="handoff" id="export" aria-labelledby="export-title">
      <div className="feature-heading">
        <div className="code-heading">
          <h2 id="export-title">{rich('Copy a layer<br>as code.')}</h2>
          <CopyButton key={text} text={text} label={t('Copy code')} keycap />
        </div>
        <p className="description">{t('Export a selection or a whole page as HTML, or ask your agent for React or Tailwind. Change the button’s label, fill, or corners to see the code update.')}</p>
      </div>
      <div className="handoff-stage">
        <div className="button-canvas">
          <div ref={layer} className="sample-layer">
            <span className="layer-name"><Icon name="component" /> SaveButton</span>
            <label className="sample-button" style={styles}>
              <span aria-hidden="true">{label || ' '}</span>
              <input
                type="text"
                value={label}
                aria-label={t('Button label')}
                maxLength={12}
                spellCheck={false}
                onFocus={(event) => event.currentTarget.select()}
                onBlur={() => setLabel(edited?.trim() || undefined)}
                onChange={(event) => setLabel(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' || event.key === 'Escape') event.currentTarget.blur()
                  if (event.key === 'Escape') setLabel(undefined)
                }}
              />
            </label>
            <span className="handles"><i /><i /><i /><i /></span>
          </div>
          <div className="button-controls" role="group" aria-label={t('Button design')}>
            {(Object.entries(fills) as [keyof typeof fills, string][]).map(([name, hex]) => (
              <button key={name} aria-label={t(`${name} fill`)} aria-pressed={color === hex} onClick={() => setColor(hex)}>
                <span style={{ background: hex }} />
              </button>
            ))}
            <label className="radius">
              <Icon name="corner" />
              <input type="range" aria-label={t('Corner radius')} aria-valuetext={t('{0} pixels', radius)} min="8" max="12" value={radius} onChange={(event) => setRadius(event.target.valueAsNumber)} />
              <span>{radius}px</span>
            </label>
          </div>
        </div>
        <div className="button-source">
          <div className="code-bar" role="group" aria-label={t('Code format')}>
            <button aria-pressed={react} onClick={() => setReact(true)}>React</button>
            <button aria-pressed={!react} onClick={() => setReact(false)}>HTML</button>
            <button role="switch" aria-checked={tailwind} onClick={() => setTailwind(!tailwind)}>Tailwind<span className="switch" /></button>
          </div>
          <Code text={text} />
          <CopyButton key={text} text={text} label={t('Copy code')} />
        </div>
      </div>
    </section>
  )
}
