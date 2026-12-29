import { useState } from 'react'
import { REPO } from './download'
import { rich, t } from './i18n'
import { scrubSound } from './sounds'
import { Icon } from './icons'
import './history.css'

const revisions = [
  { id: '90d5e43', label: 'Add the sunrise and a tear-off stub' },
  { id: '6b246ab', label: 'Try the blue palette' },
  { id: '8e53c26', label: 'Lay out the boarding pass' },
] as const

function BoardingPass({ version }: { version: number }) {
  return (
    <div className="boarding-pass" data-version={version} lang="en" aria-hidden="true">
      <div className="ticket-main">
        <div className="airline">
          <span>
            <svg viewBox="0 0 42 23" aria-hidden="true">
              <path d="M4 20a17 17 0 0 1 34 0zm-4 3v-1.6h42V23z" fill="currentColor" />
              <path d="M15 12v2m11-2v2m-8 1.5q2.5 3 5.5 0" fill="none" stroke="var(--ticket)" strokeWidth="2" strokeLinecap="round" />
            </svg>
            Sunair
          </span>
          <span>BOARDING PASS</span>
        </div>
        <div className="airports">
          <div>SFO<small>San Francisco</small></div>
          <svg viewBox="0 0 100 40" aria-hidden="true">
            <path d="M0 20h27m47 0h26" stroke="currentColor" strokeDasharray="3 4" strokeWidth="1.5" />
            <path fill="currentColor" d="m32 11 4 1 5 5h7L41 2h5l12 15h7q6 0 6 3t-6 3h-7L46 38h-5l7-15h-7l-5 5-4 1 3-9Z" />
          </svg>
          <div>HND<small>Tokyo</small></div>
        </div>
        <div className="flight-data">
          <span>FLIGHT<b>SA 215</b></span>
          <span>GATE<b>G12</b></span>
          <span>SEAT<b>7A</b></span>
          <span>BOARDING<b>08:45</b></span>
        </div>
      </div>
      <div className="ticket-stub">
        <div className="ticket-sun">
          <svg viewBox="0 0 100 100" fill="none" stroke="currentColor" strokeWidth="4" strokeLinecap="round">
            {Array.from({ length: 14 }, (_, i) => <path key={i} d="M50 4v12" transform={`rotate(${i * 360 / 14} 50 50)`} />)}
            <circle cx="50" cy="50" r="26" />
            <path d="M42 43v6m16-6v6M40 56q10 12 20 0" />
          </svg>
        </div>
        <div className="barcode" />
        <small>SA215 / 7A</small>
      </div>
    </div>
  )
}

export function GitHistory() {
  const [selected, setSelected] = useState(0)
  const [split, setSplit] = useState(false)
  const [percent, setPercent] = useState(50)
  const revision = revisions[selected]
  const before = selected === revisions.length - 1 ? 0 : selected + 1
  return (
    <section className="git-history" id="git" aria-labelledby="git-title">
      <div className="git-copy">
        <h2 className="section-title" id="git-title">{rich('Your canvas, <em>in Git.</em>', { em: text => <em>{text}</em> })}</h2>
        <p className="description">{t('Sheet saves each top-level frame as a file in your project. Commit it with your code, compare designs in a pull request, or restore a past design.')}</p>
        <a className="text-link" href={`${REPO}/blob/main/docs/git.md`}>{t('How Git works in Sheet')} <Icon name="arrow" /></a>
        <div role="group" className="commits" aria-label={t('Preview a commit')}>
          <div className="commit-head"><Icon name="branch" /><code>main</code><span>{t('Preview a commit')}</span></div>
          {revisions.map(({ id, label }, index) => (
            <button key={id} data-ruido={selected === index ? undefined : 'stamp'} data-ruido-pitch={-index * 2} aria-pressed={selected === index} onClick={() => {
              setSelected(index)
              setPercent(50)
            }}>
              <span className="commit-mark" />
              <span>{t(label)}</span>
              <code>{id}</code>
            </button>
          ))}
        </div>
      </div>
      <div className="git-visual" data-split={split}>
        <div className="git-file" aria-live="polite">
          <Icon name="file" /> designs/boarding-pass <span>/</span> {revision.id}
        </div>
        <div className="ticket-tilt" key={revision.id}>
          <div className="ticket-version" style={split ? { clipPath: `inset(0 0 0 ${percent}%)` } : undefined}>
            <BoardingPass version={selected} />
          </div>
          {split && <>
            <div className="ticket-version" style={{ clipPath: `inset(0 ${100 - percent}% 0 0)` }}>
              <BoardingPass version={before} />
            </div>
            <div className="split-line" style={{ left: `${percent}%` }}><span><Icon name="next" /><Icon name="next" /></span></div>
            <input onInput={scrubSound} type="range" min="0" max="100" step="1" value={percent}
              onChange={event => setPercent(event.currentTarget.valueAsNumber)}
              aria-label={t('Compare commits {0} and {1}', revisions[before].id, revision.id)} />
          </>}
        </div>
        <div className="diff-controls">
          {split && <code>{revisions[before].id}</code>}
          <button className="button primary" data-ruido={split ? 'close' : 'open'} aria-pressed={split} onClick={() => { setPercent(50); setSplit(!split) }}>
            <Icon name={split ? 'close' : 'split'} />{t(split ? 'Close comparison' : 'Compare changes')}
          </button>
          {split && <code>{revision.id}</code>}
        </div>
      </div>
    </section>
  )
}
