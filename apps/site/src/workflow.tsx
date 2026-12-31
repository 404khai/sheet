import { useReducedMotion } from './playback'
import { useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { motion, useInView } from 'motion/react'
import paper from '../../native/apps/sheet/icons/paper.svg?inline'
import sketch from '../../native/apps/sheet/icons/sketch.svg?inline'
import penpot from '../../native/apps/sheet/icons/penpot.svg?inline'
import figma from '../../native/apps/sheet/icons/figma.svg?inline'
import offset from '../../native/apps/sheet/src/onboarding/offset.svg?inline'
import forma from '../../native/apps/sheet/src/onboarding/forma.svg?inline'
import bloom from '../../native/apps/sheet/src/onboarding/bloom.svg?inline'
import { WEB_CAPTURE } from './download'
import { rich, t, type Message } from './i18n'
import { Icon } from './icons'
import { AgentMark, type Agent } from './marks'
import './workflow.css'

const sources = [
  {
    name: 'Figma',
    title: 'Forma',
    art: <img src={forma} alt="" draggable={false} />,
    label: 'Forma.fig',
    color: '#254afd',
    ink: '#fffdeb',
    text: 'Open a .fig file or paste layers. Text stays editable and auto layout becomes CSS flexbox. For a Figma link, use a personal access token.',
    icon: <img src={figma} alt="" />,
  },
  {
    name: 'Paper',
    title: 'Echo',
    art: <svg viewBox="0 0 200 200" aria-hidden="true">
      {Array.from({ length: 10 }, (_, i) => (
        <ellipse key={i} cx="100" cy="50" rx="27" ry="48" transform={`rotate(${i * 36} 100 100)`} fill="currentColor" />
      ))}
      <circle cx="100" cy="100" r="44" fill="#ffb5ce" />
      <circle cx="100" cy="100" r="29" fill="currentColor" />
    </svg>,
    label: 'Echo · Paper',
    color: '#ffb5ce',
    ink: '#853057',
    text: 'Paste a public Paper link to copy every page, or paste just the layers you need. Components become editable layers.',
    icon: <img src={paper} alt="" />,
  },
  {
    name: 'Sketch',
    title: 'Prism',
    art: <svg viewBox="0 0 200 200" fill="currentColor" aria-hidden="true">
      {Array.from({ length: 5 }, (_, i) => (
        <path key={i} d="M0 0Q82 6 94 82Q106 6 188 0Q106 38 94 116Q82 38 0 0" transform={`translate(6 ${i * 20})`} />
      ))}
    </svg>,
    label: 'Prism.sketch',
    color: '#ffce32',
    ink: '#1f2738',
    text: 'Bring in a .sketch file from your computer. Check the import report for any effects you’ll need to adjust.',
    icon: <img src={sketch} alt="" />,
  },
  {
    name: 'Penpot',
    title: 'Flow',
    art: <svg viewBox="0 0 200 200" fill="none" stroke="currentColor" strokeWidth="5" aria-hidden="true">
      {Array.from({ length: 16 }, (_, i) => (
        <path key={i} d="M-10 50Q10 10 50 50T110 50T170 50T230 50" transform={`translate(0 ${i * 10})`} />
      ))}
    </svg>,
    label: 'Flow.penpot',
    color: '#72e1cc',
    ink: '#134559',
    text: 'Open a .penpot file saved in the verbose archive format. Boards, groups, text, and shapes become layers.',
    icon: <img src={penpot} alt="" />,
  },
  {
    name: 'Website',
    title: 'Bloom',
    art: <img src={bloom} alt="" draggable={false} />,
    label: 'Bloom · Web',
    color: '#fff2ce',
    ink: '#271c16',
    text: 'Give your agent a URL or use <a>Sheet Web Capture</a> in Chrome. You can rewrite a headline or swap a photo right on the captured page.',
    icon: <svg viewBox="0 0 32 32" aria-hidden="true">
      <path fill="#ea4335" d="M2.14 8A16 16 0 0 1 29.86 8H16a8 8 0 0 0-6.93 12Z" />
      <path fill="#34a853" d="M2.14 8l6.93 12a8 8 0 0 0 13.86 0L16 32A16 16 0 0 1 2.14 8Z" />
      <path fill="#fbbc04" d="M16 32l6.93-12A8 8 0 0 0 16 8h13.86A16 16 0 0 1 16 32Z" />
      <circle cx="16" cy="16" r="7.35" fill="#4285f4" stroke="white" strokeWidth="1.6" />
    </svg>,
  },
  {
    name: 'HTML',
    title: 'Offset',
    art: <img src={offset} alt="" draggable={false} />,
    label: 'Offset.html',
    color: '#ff692a',
    ink: '#241b17',
    text: 'Paste a snippet or open an HTML file. Sheet turns the markup and CSS into layers you can move, resize, and restyle.',
    icon: <svg viewBox="0 0 24 26" aria-hidden="true">
      <path fill="#f25721" fillRule="evenodd" d="M1 1h22l-2 21-9 3-9-3zM5.2 5h13.6l-.27 2.66H8.15l.27 2.6h9.86l-.7 8.2L12 20.25 6.36 18.5l-.35-4.22H8.7l.2 2.15 3.1 1 3.05-1 .32-3.5H5.92z" />
    </svg>,
  },
  {
    name: 'React',
    title: 'Orbit',
    art: <svg viewBox="0 0 200 200" fill="none" stroke="currentColor" strokeWidth="4" aria-hidden="true">
      {Array.from({ length: 18 }, (_, index) => (
        <rect key={index} x="29" y="29" width="142" height="142" rx="39" transform={`rotate(${index * 5} 100 100)`} />
      ))}
      <circle cx="100" cy="100" r="20" fill="currentColor" />
    </svg>,
    label: 'Orbit.tsx',
    color: '#d1f678',
    ink: '#174620',
    text: 'Paste a JSX or TSX component into the Components panel. Edit its layers and props without running your project.',
    icon: <svg viewBox="-12 -11 24 22" fill="none" stroke="#008db5" aria-hidden="true">
      <circle r="2" fill="#008db5" stroke="none" />
      {[0, 60, 120].map((angle) => <ellipse key={angle} rx="11" ry="4.2" transform={`rotate(${angle})`} />)}
    </svg>,
  },
] as const satisfies readonly {
  name: string; title: string; art: ReactNode; label: string
  color: string; ink: string; text: Message; icon: ReactNode
}[]

export type ImportSource = typeof sources[number]['name']

function fitTitle(element: HTMLElement | null) {
  if (!element) return
  element.style.fontSize = ''
  if (element.scrollWidth > element.clientWidth) {
    element.style.fontSize = `${(element.clientWidth - 2) / element.scrollWidth}em`
  }
}

export function ImportDesign({ source, select }: { source: ImportSource; select: (source: ImportSource) => void }) {
  const active = sources.findIndex(item => item.name === source)
  const [titles, setTitles] = useState<string[]>(() => sources.map(item => item.title))
  const reduce = useReducedMotion()
  const desk = useRef<HTMLDivElement>(null)
  const open = useInView(desk, { once: true, amount: 0.25 })
  const field = useRef<HTMLInputElement>(null)

  function rename(value: string) {
    setTitles((items) => items.map((title, index) => index === active ? value : title))
  }

  return (
    <section id="import" className="import-section split" aria-labelledby="import-title">
      <div className="import-copy">
        <h2 className="section-title" id="import-title">{rich('Bring your <mark>work.</mark>', { mark: (text) => <span className="redraw">
          <em>{text}</em>
          <span className="redraw-mark" key={active} data-drawn={open || reduce} aria-hidden="true">
            <svg viewBox="0 0 200 16" fill="none">
              <path d="M3 13C52 4 119 2 197 7" pathLength="1" stroke="currentColor" strokeWidth="4" strokeLinecap="round" />
            </svg>
            <span><img src="/art/stickers/pencil.webp" loading="lazy" draggable={false} alt="" /></span>
          </span>
        </span> })}</h2>
        <div className="source-options" role="group" aria-label={t('Import a design from')}>
          {sources.map((source, index) => (
            <button key={source.name} data-ruido={index === active ? undefined : 'turn'} data-tool={source.name} aria-pressed={index === active} onClick={() => select(source.name)}>
              {source.icon}
              {source.name === 'Website' ? t(source.name) : source.name}
            </button>
          ))}
        </div>
        <p className="description" aria-live="polite"><span key={active}>{rich(sources[active].text, { a: (text) => <a href={WEB_CAPTURE}>{text}</a> })}</span></p>
        {sources[active].name === 'Website'
          ? <a className="edit-print" href={WEB_CAPTURE}><Icon name="globe" />{t('Install Chrome extension')}</a>
          : <button data-ruido="tap" className="edit-print" onClick={() => field.current?.focus()}>
            <Icon name="type" /> {t('Try editing the title')}
          </button>}
      </div>
      <div className="print-desk" ref={desk} role="group" aria-label={t('Explore the imported prints')}>
        {sources.map((print, index) => {
          const selected = index === active
          // Fan the remaining posters out on both sides of the active print.
          const middle = Math.floor(sources.length / 2)
          const slot = (index - active + middle + sources.length) % sources.length - middle
          const spread = open || reduce
          return (
            <motion.div
              key={print.title}
              className="print"
              data-selected={selected}
              initial={false}
              animate={{
                x: `${slot * (spread ? 34 : 4)}%`,
                y: `${!spread ? 6 : selected ? -9 : 2 * slot ** 2}%`,
                rotate: !spread ? slot * 2 : selected ? 0 : slot * 8,
                scale: selected ? 1.19 : .98,
              }}
              transition={reduce ? { duration: 0 } : { type: 'spring', duration: 0.46, bounce: 0.12 }}
              style={{ '--stock': print.color, '--dye': print.ink, zIndex: middle + 1 - Math.abs(slot) } as CSSProperties}
            >
              <button
                className="print-face"
                data-ruido={selected ? 'tap' : 'turn'}
                aria-label={`${titles[index]} 0${index + 1}: ${selected ? t('Edit title') : t('Show {0} import', print.name === 'Website' ? t(print.name) : print.name)}`}
                onClick={() => selected ? field.current?.focus() : select(print.name)}
              >
                {!selected && <span ref={fitTitle}>{titles[index]} </span>}
                <sup>0{index + 1}</sup>
                {print.art}
              </button>
              {selected && (
                <input
                  ref={(element) => { field.current = element; fitTitle(element) }}
                  aria-label={t('Print title')}
                  maxLength={6}
                  spellCheck={false}
                  value={titles[active]}
                  onChange={(event) => rename(event.target.value)}
                  onFocus={(event) => event.currentTarget.select()}
                  onBlur={() => { if (!titles[active].trim()) rename(print.title) }}
                  onKeyDown={(event) => {
                    if (event.key === 'Escape') rename(print.title)
                    if (event.key === 'Enter' || event.key === 'Escape') event.currentTarget.blur()
                  }}
                />
              )}
              <span className="handles"><i /><i /><i /><i /></span>
              <span className="print-label">
                <Icon name="cursor" />
                <span>{print.icon}{print.label}</span>
              </span>
            </motion.div>
          )
        })}
      </div>
    </section>
  )
}

const notes = [
  { label: 'Title', comment: 'Could the trail name sit on the photo?', reply: 'I moved it onto the photo and darkened the lower edge so the title stays legible.' },
  { label: 'Details', comment: 'How far is it, and how long will it take?', reply: 'I added distance, ascent, and hiking time just below the photo.' },
  { label: 'Cover', comment: 'Use the photo with the hiker on the ridge.', reply: 'I swapped the lake for the Seceda ridgeline and kept the hiker in the frame.' },
] as const

export function Review({ agent }: { agent: Agent }) {
  const [note, setNote] = useState(0)
  const [version, setVersion] = useState<'original' | 'draft' | 'applied'>('draft')
  const applied = version === 'applied'
  const draft = version !== 'original'
  const reduce = useReducedMotion()
  return (
    <section className="review-section split" id="review" aria-labelledby="review-heading">
      <div className="review-visual" data-draft={draft} data-applied={applied}>
        <div className="route-card">
          <div className="route-photo">
            <img src="/art/braies.webp" loading="lazy" alt="" />
            <img src="/art/seceda.webp" loading="lazy" alt="" />
          </div>
          <div className="route-title">Seceda</div>
          <div className="route-stats" aria-hidden={!draft}>
            <span>{t('Distance')}<b>8.9 km</b></span><span>{t('Ascent')}<b>560 m</b></span><span>{t('Duration')}<b>3 h 20</b></span>
          </div>
          <p>{t('Follow the grassy ridge above Val Gardena, with the Odle peaks just ahead.')}</p>
          {notes.map(({ label }, index) => (
            <button
              key={label}
              className="pin"
              data-ruido="select" data-ruido-pitch={index * 2}
              data-pin={index}
              aria-pressed={index === note}
              aria-label={t('Comment {0}: {1}', index + 1, t(label))}
              disabled={applied}
              onClick={() => setNote(index)}
            >
              <span>{applied ? <Icon name="check" /> : index + 1}</span>
            </button>
          ))}
        </div>
        <div className="compare-toggle" role="group" aria-label={t('Review version')}>
          {applied ? <span className="applied"><Icon name="check" /> {t('Resolved')}</span> : (
            <>
              <motion.span
                className="toggle-track"
                initial={false}
                animate={{ x: draft ? '100%' : '0%' }}
                transition={reduce ? { duration: 0 } : { type: 'spring', duration: 0.28, bounce: 0.05 }}
              />
              <button data-ruido={draft ? 'off' : undefined} aria-pressed={!draft} onClick={() => setVersion('original')}>{t('Original')}</button>
              <button data-ruido={draft ? undefined : 'on'} aria-pressed={draft} onClick={() => setVersion('draft')}>{t('Edited')}</button>
            </>
          )}
        </div>
      </div>
      <div className="review-copy">
        <h2 className="section-title" id="review-heading">{rich('Feedback on <em>the canvas.</em>', { em: text => <em>{text}</em> })}</h2>
        <p className="description">{t('Pin a note to a layer. Assign it to your agent, compare the result, and resolve the thread when it looks right.')}</p>
        <div className="notes" aria-live="polite">
          <div className="review-note" key={note}>
            <div>
              <span className="note-index">{note + 1}</span>
              <b>{t('You')}</b>
              <p>{t(notes[note].comment)}</p>
            </div>
            <div>
              <AgentMark name={agent} />
              <b>{agent}</b>
              <p>{t(notes[note].reply)}</p>
            </div>
          </div>
          <div className="resolve">
            <button className="button primary" data-ruido={applied ? 'lift' : 'success'} onClick={() => setVersion(applied ? 'original' : 'applied')}>
              <Icon name={applied ? 'reset' : 'check'} /> {t(applied ? 'Reopen' : 'Resolve')}
            </button>
            {applied ? <span>{t('3 comments resolved')}</span> : (
              <div className="thread-pager">
                <button data-ruido="tap" aria-label={t('Previous comment')} onClick={() => setNote((note + notes.length - 1) % notes.length)}><Icon name="next" /></button>
                <span>{note + 1} / {notes.length}</span>
                <button data-ruido="tap" aria-label={t('Next comment')} onClick={() => setNote((note + 1) % notes.length)}><Icon name="next" /></button>
              </div>
            )}
          </div>
        </div>
      </div>
    </section>
  )
}
