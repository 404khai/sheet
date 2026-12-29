import { useLayoutEffect, useRef, useState } from 'react'
import codeIcon from '../../native/apps/sheet/icons/export/code.svg?inline'
import printIcon from '../../native/apps/sheet/icons/export/document.svg?inline'
import pictureIcon from '../../native/apps/sheet/icons/export/image.svg?inline'
import phoneIcon from '../../native/apps/sheet/icons/export/mobile.svg?inline'
import sceneIcon from '../../native/apps/sheet/icons/export/scene.svg?inline'
import vectorIcon from '../../native/apps/sheet/icons/export/vector.svg?inline'
import { SourceCode } from './code'
import { CopyButton } from './copy-button'
import { rich, t } from './i18n'
import { scrubSound } from './sounds'
import { Icon } from './icons'
import './handoff.css'

const fills = {
  Ink: '#000000',
  Cobalt: '#0757f8',
  Pine: '#005f5a',
  Clay: '#b33f12',
}

const formats = ['React', 'HTML', 'Expo'] as const
type Format = typeof formats[number]

function snippet(format: Format, tailwind: boolean, label: string, color: string, radius: number) {
  const text = label.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  const jsx = /[{}]/.test(label) ? `{${JSON.stringify(label)}}` : text
  if (format === 'Expo') {
    return `import { Pressable, Text }
  from 'react-native'

type Props = { onPress: () => void }

export function SaveButton(p: Props) {
  return (
    <Pressable {...p} style={{
      backgroundColor: '${color}',
      borderRadius: ${radius},
      paddingVertical: 12,
      paddingHorizontal: 24,
    }}>
      <Text style={{ color: '#fff' }}>
        ${jsx}
      </Text>
    </Pressable>
  )
}`
  }
  const classes = [
    `bg-[${color}] text-white`,
    `rounded-[${radius}px] border-0`,
    'px-[24px] py-[12px]',
    'font-[family-name:Allo]',
    'text-[16px] font-medium',
    'leading-[24px]',
  ]
  if (format === 'React') {
    const props = tailwind
      ? `className="
${classes.map(line => '        ' + line).join('\n')}
      "`
      : `style={{
        background: '${color}',
        color: '#fff',
        border: 0,
        borderRadius: ${radius},
        padding: '12px 24px',
        font: '500 16px/1.5 Allo',
      }}`
    return `export function SaveButton() {
  return (
    <button type="button"
      ${props}>
      ${jsx}
    </button>
  )
}`
  }

  const props = tailwind
    ? `class="
${classes.map(line => '  ' + line).join('\n')}
"`
    : `style="
  background: ${color};
  color: #fff;
  border: 0;
  border-radius: ${radius}px;
  padding: 12px 24px;
  font: 500 16px/1.5 Allo;
"`
  return `<button type="button" ${props}>
  ${text}
</button>`
}

const outputs = [
  [pictureIcon, 'Images', 'PNG · JPG · WebP', 'Export a frame or selection as PNG, JPG, or WebP.'],
  [vectorIcon, 'Vectors', 'SVG', 'Copy editable SVG paths, shapes, and text.'],
  [printIcon, 'Documents', 'PDF · JSON', 'Save a PDF page, or the whole document as JSON.'],
  [codeIcon, 'Web code', 'HTML · React', 'Copy HTML or ask your agent for React and Tailwind.'],
  [phoneIcon, 'Mobile', 'Expo · TSX', 'Turn a phone or tablet frame into an Expo project or TSX.'],
  [sceneIcon, '3D', 'Three.js', 'Export a Three.js scene as an editable TypeScript module.'],
] as const

function OutputShelf() {
  const [selected, setSelected] = useState(3)
  return (
    <div className="outputs">
      <div role="group" aria-label={t('Export formats')}>
        {outputs.map(([icon, name, formats], index) => (
          <button key={name} data-ruido={selected === index ? undefined : 'turn'} onClick={() => setSelected(index)} aria-pressed={selected === index}>
            <img src={icon} width="74" height="74" alt="" loading="lazy" />
            <strong>{t(name)}</strong>
            <span>{formats}</span>
          </button>
        ))}
      </div>
      <p aria-live="polite"><span key={selected}>{t(outputs[selected][3])}</span></p>
    </div>
  )
}

export function Handoff() {
  const [color, setColor] = useState(fills.Cobalt)
  const [radius, setRadius] = useState(14)
  const [edited, setLabel] = useState<string>()
  const label = edited ?? t('Save trail')
  const [format, setFormat] = useState<Format>('React')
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
    background: color,
    color: '#fff',
    font: '500 16px/1.5 Allo',
    padding: '12px 24px',
    border: 0,
    borderRadius: radius,
  }
  const text = snippet(format, tailwind, label, color, radius)

  return (
    <section className="handoff" id="export" aria-labelledby="export-title">
      <div className="feature-heading">
        <div className="code-heading">
          <h2 className="section-title" id="export-title">{rich('Take the <em>code.</em>', { em: text => <em>{text}</em> })}</h2>
          <CopyButton key={text} text={text} label={t('Copy code')} keycap />
        </div>
        <p className="description">{t('Change the label, fill, or corners. Copy the result for the web or try the Expo version for React Native.')}</p>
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
              <button key={name} data-ruido={color === hex ? undefined : 'paint'} aria-label={t(`${name} fill`)} aria-pressed={color === hex} onClick={() => setColor(hex)}>
                <span style={{ background: hex }} />
              </button>
            ))}
            <label className="radius">
              <Icon name="corner" />
              <input onInput={scrubSound} type="range" aria-label={t('Corner radius')} aria-valuetext={t('{0} pixels', radius)} min="0" max="24" value={radius} onChange={(event) => setRadius(event.target.valueAsNumber)} />
              <span>{radius}px</span>
            </label>
          </div>
        </div>
        <div className="button-source">
          <div className="code-bar" role="group" aria-label={t('Code format')}>
            {formats.map(item => (
              <button key={item} data-ruido={format === item ? undefined : 'select'} aria-pressed={format === item} onClick={() => setFormat(item)}>
                {item}
              </button>
            ))}
            {format !== 'Expo' && (
              <button role="switch" data-ruido={tailwind ? 'off' : 'on'} aria-checked={tailwind} onClick={() => setTailwind(!tailwind)}>
                Tailwind<span className="switch" />
              </button>
            )}
          </div>
          <SourceCode key={format + tailwind} text={text} label={label} numbered />
          <div className="code-actions">
            <span><Icon name="file" />{format === 'HTML' ? 'button.html' : 'SaveButton.tsx'}</span>
            <CopyButton key={text} text={text} label={t('Copy code')} />
          </div>
        </div>
      </div>
      <OutputShelf />
    </section>
  )
}
