import { useEffect, useRef, useState } from 'react'
import { Agents } from './agents'
import { Christmas } from './christmas'
import { detectMacChip, detectPlatform, macChipIds, macChips, macDownload, RELEASES, REPO, WEB_CAPTURE, WEB_EDITOR, type MacChip } from './download'
import { Comparison } from './comparison'
import { Credits } from './credits'
import { DownloadDialog } from './download-dialog'
import { Handoff } from './handoff'
import { GitHistory } from './history'
import { ImportDesign, Review, type ImportSource } from './workflow'
import { Questions } from './faq'
import { chooseLanguage, languageName, t } from './i18n'
import { languages, type LanguageName } from './pages'
import { bindSounds, playSound } from './sounds'
import { Icon, DownloadIcon } from './icons'
import { GitHubMark, PlatformMark, type Agent } from './marks'
import { useHydrated } from './playback'
import { Picker } from './picker'
import type { Competitor } from './products'
import { Prototype } from './prototype'
import { SceneDemo } from './scene'
import { Showcase } from './showcase'
import { Toolkit } from './toolkit'
import { PaperPlane } from './sticker'
import { chooseTheme, currentTheme, followSystem } from './theme'

const platform = import.meta.env.SSR ? null : detectPlatform()
const macChip = platform === 'macOS' ? detectMacChip() : null

type DownloadProps = { chip: MacChip | null | undefined; onDownload: () => void }

function Brand() {
  return (
    <a data-ruido="tap" className="brand" href="#main" aria-label={t('Sheet home')}>
      <img src="/sheet.png?v=kit" width="36" height="36" alt="" />
      Sheet
    </a>
  )
}

const languageNames = Object.keys(languages) as LanguageName[]

function LanguagePicker() {
  return (
    <Picker
      className="icon-button language"
      label={t('Language')}
      value={languageName()}
      displayValue=""
      options={languageNames}
      onChange={chooseLanguage}
      icon={(name, chosen) => chosen && <Icon key={name} name="globe" />}
    />
  )
}

function GitHub() {
  const [stars, setStars] = useState<number>()
  const count = stars?.toLocaleString('en', { notation: 'compact' })
  useEffect(() => {
    const cacheKey = 'sheet-site:stars'
    try {
      const value = sessionStorage.getItem(cacheKey)
      if (value && Number.isInteger(Number(value))) {
        setStars(Number(value))
        return
      }
    } catch {}
    const controller = new AbortController()
    fetch('https://api.github.com/repos/DeepanshuMishraa/sheet', { signal: controller.signal })
      .then((res) => res.ok ? res.json() : null)
      .then((data) => {
        if (typeof data?.stargazers_count !== 'number') return
        setStars(data.stargazers_count)
        sessionStorage.setItem(cacheKey, String(data.stargazers_count))
      })
      .catch(() => {})
    return () => controller.abort()
  }, [])
  return (
    <a data-ruido="tap" className="github" href={REPO} aria-label={count ? t('GitHub {0} stars, Sheet source code', count) : t('Sheet on GitHub')}>
      <GitHubMark />
      {count ? (
        <span className="star-count">
          <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor" aria-hidden="true">
            <path d="M7.1 1.4a1 1 0 0 1 1.8 0l1.75 3.55 3.9.56a1 1 0 0 1 .56 1.71l-2.83 2.75.67 3.9a1 1 0 0 1-1.45 1.05L8 13.08l-3.5 1.84a1 1 0 0 1-1.45-1.05l.67-3.9L.89 7.22a1 1 0 0 1 .56-1.71l3.9-.56z" />
          </svg>
          {count}
        </span>
      ) : <span>GitHub</span>}
    </a>
  )
}

const links = [
  ['demo', 'cursor', 'Interactive editor'],
  ['compare', 'split', 'Compare'],
  ['import', 'layers', 'Import designs'],
  ['git', 'branch', 'Git history'],
  ['three', 'atom', '3D scenes'],
  ['tools', 'shapes', 'Design tools'],
  ['agents', 'agent', 'Connect an agent'],
  ['review', 'comment', 'Review edits'],
  ['play', 'play', 'Play a prototype'],
  ['export', 'code', 'Export code'],
  ['faq', 'book', 'FAQ'],
] as const

function Header({ onTheme, ...download }: DownloadProps & { onTheme: () => void }) {
  const ready = useHydrated()
  const mast = useRef<HTMLElement>(null)
  const menu = useRef<HTMLDetailsElement>(null)
  useEffect(() => {
    const header = mast.current
    const details = menu.current
    if (!header || !details) return
    let last = 0
    function scroll() {
      const y = Math.max(0, window.scrollY)
      if (Math.abs(y - last) < 10 && y > 48) return
      header?.classList.toggle('floating', y > 48)
      header?.classList.toggle('away', y > 90 && y > last)
      last = y
    }
    function outside(event: PointerEvent) {
      if (details?.open && !details.contains(event.target as Node)) details.open = false
    }
    scroll()
    window.addEventListener('scroll', scroll, { passive: true })
    document.addEventListener('pointerdown', outside)
    return () => {
      window.removeEventListener('scroll', scroll)
      document.removeEventListener('pointerdown', outside)
    }
  }, [])

  return (
    <header className="mast" ref={mast}>
      <Brand />
      <nav aria-label={t('Main')}>
        <details
          ref={menu}
          className="more"
          onKeyDown={(event) => {
            if (event.key !== 'Escape') return
            if (event.currentTarget.open) playSound('close')
            event.currentTarget.open = false
            event.currentTarget.querySelector('summary')?.focus()
          }}
          onBlur={(event) => {
            if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) event.currentTarget.open = false
          }}
        >
          <summary onClick={() => playSound(menu.current?.open ? 'close' : 'open')}><span>{t('Features')}</span><span>{t('Menu')}</span><Icon name="down" /></summary>
          <div className="section-links">
            {links.map(([id, icon, title]) => (
              <a data-ruido="tap" key={id} href={`#${id}`} onClick={() => { if (menu.current) menu.current.open = false }}>
                <Icon name={icon} />{t(title)}
              </a>
            ))}
            <a href={WEB_EDITOR}><Icon name="link" />{t('Web editor')}</a>
            <a href={WEB_CAPTURE}><Icon name="globe" />{t('Install Chrome extension')}</a>
            <a className="menu-docs" href={`${REPO}/tree/main/docs`}><Icon name="book" />{t('Docs')}</a>
          </div>
        </details>
        <a data-ruido="tap" href="#compare">{t('Compare')}</a>
        <a data-ruido="tap" href="#agents">{t('Agents')}</a>
        <a data-ruido="tap" href="#faq">{t('FAQ')}</a>
        <a href={`${REPO}/tree/main/docs`}>{t('Docs')}</a>
      </nav>
      <div className="mast-actions">
        <GitHub />
        <Christmas />
        <LanguagePicker />
        <button className="icon-button theme" onClick={onTheme}
          aria-label={t(!ready || currentTheme() === 'light' ? 'Switch to dark theme' : 'Switch to light theme')}>
          <Icon name="moon" />
          <Icon name="sun" />
        </button>
        <DownloadButton compact {...download} />
      </div>
    </header>
  )
}

function DownloadButton({ compact, chip, onDownload }: DownloadProps & { compact?: boolean }) {
  const className = compact ? 'small-download' : 'button primary'
  const ready = useHydrated()
  const label = platform ? t('Download for {0}', platform === 'macOS' ? 'Mac' : platform) : t('Download Sheet')
  const content = compact
    ? <>{t('Download')} <DownloadIcon /></>
    : <>{platform ? <PlatformMark target={platform} /> : <DownloadIcon />}{label}</>

  if (!ready) {
    return <a className={className} href={`${RELEASES}/latest`}>{t(compact ? 'Download' : 'Download Sheet')} <DownloadIcon /></a>
  }
  if (platform !== 'macOS') {
    return <button className={className} aria-haspopup="dialog" onClick={onDownload}>{content}</button>
  }
  if (chip === undefined) return <button className={className} aria-busy="true" disabled>{content}</button>
  if (chip) return <a className={className} data-ruido="stamp" href={macDownload(chip)}>{content}</a>

  return (
    <span className={`${className} mac-downloads`} role="group" aria-label={label}>
      {macChipIds.map(key => (
        <a key={key} href={macDownload(key)} data-ruido="stamp" aria-label={`${label} · ${t(macChips[key])}`}>
          <DownloadIcon />{t(macChips[key])}
        </a>
      ))}
    </span>
  )
}

function Closing({ onChoose, ...download }: DownloadProps & { onChoose: () => void }) {
  return (
    <section className="closing" id="download">
      <img className="closing-art" loading="lazy" src="/art/murmur-type.webp" alt="" />
      <PaperPlane />
      <img className="closing-logo" src="/sheet.png?v=kit" width="80" height="80" alt="" />
      <h2>{t('Start with a blank Sheet.')}</h2>
      <p className="intro">{t('Free and open source. No account needed.')}</p>
      <DownloadButton {...download} />
      <div id="platforms">
        <button onClick={onChoose} aria-haspopup="dialog">{t('macOS, Windows & Linux')} <Icon name="next" /></button>
      </div>
    </section>
  )
}

export function App() {
  const [downloading, setDownloading] = useState<'download' | 'choose' | null>(null)
  const [chip, setChip] = useState<MacChip | null>()
  const [agent, setAgent] = useState<Agent>('Claude Code')
  const [source, setSource] = useState<ImportSource>('Figma')
  const [other, setOther] = useState<Competitor>('Figma')
  const [theme, setTheme] = useState(currentTheme)
  useEffect(() => { macChip?.then(setChip) }, [])
  useEffect(() => followSystem(setTheme), [])
  useEffect(bindSounds, [])

  function switchTheme() {
    const next = theme === 'light' ? 'dark' : 'light'
    playSound(next === 'dark' ? 'night' : 'day')
    chooseTheme(next)
    setTheme(next)
  }

  function compare(name: Competitor) {
    playSound('select')
    setOther(name)
    setSource(name)
  }

  function open(mode: 'download' | 'choose') {
    playSound('open')
    setDownloading(mode)
  }

  useEffect(() => {
    function redirectGuide() {
      if (location.hash !== '#guides') return
      history.replaceState(null, '', '#import')
      document.getElementById('import')?.scrollIntoView({ behavior: 'instant' })
    }
    redirectGuide()
    window.addEventListener('hashchange', redirectGuide)
    return () => window.removeEventListener('hashchange', redirectGuide)
  }, [])

  const download = { chip, onDownload: () => open('download') }
  return (
    <>
      <a href="#main" className="skip">{t('Skip to content')}</a>
      <Header {...download} onTheme={switchTheme} />
      <main id="main">
        <Showcase download={<DownloadButton {...download} />} agent={agent} onCompare={compare} onTheme={switchTheme} />
        <Comparison other={other} select={compare} />
        <div id="features">
          <ImportDesign source={source} select={setSource} />
          <GitHistory />
          <SceneDemo />
          <Toolkit />
          <div className="collaboration">
            <Agents active={agent} select={setAgent} />
            <Review agent={agent} />
          </div>
          <Prototype />
          <Handoff />
        </div>
        <Questions />
        <Credits />
        <Closing {...download} onChoose={() => open('choose')} />
      </main>
      {downloading && <DownloadDialog initial={platform ?? 'macOS'} initialChip={chip ?? 'arm64'} direct={downloading === 'download'} onClose={() => {
        playSound('close')
        setDownloading(null)
      }} />}
    </>
  )
}
