import { useEffect, useRef, useState } from 'react'
import { Agents } from './agents'
import { Christmas } from './christmas'
import { detectPlatform, REPO } from './download'
import { Credits } from './credits'
import { DownloadDialog } from './download-dialog'
import { Handoff } from './handoff'
import { ImportDesign, Review } from './workflow'
import { Questions } from './faq'
import { chooseLanguage, languages, t, useLanguage, type LanguageName } from './i18n'
import { Icon, DownloadIcon } from './icons'
import { HomebrewInstall } from './install-command'
import { GitHubMark, PlatformMark, type Agent } from './marks'
import { Picker } from './picker'
import { Prototype } from './prototype'
import { Showcase } from './showcase'
import { PaperPlane } from './sticker'
import { chooseTheme, currentTheme, followSystem } from './theme'

const platform = detectPlatform()

function Brand() {
  return (
    <a className="brand" href="#main" aria-label={t('Sheet home')}>
      <img src="/sheet.png?v=kit" width="36" height="36" alt="" />
      Sheet
    </a>
  )
}

function ThemeToggle() {
  const [theme, setTheme] = useState(currentTheme)
  useEffect(() => followSystem(setTheme), [])
  const next = theme === 'light' ? 'dark' : 'light'
  return (
    <button
      className="icon-button theme"
      aria-label={t(`Switch to ${next} theme`)}
      onClick={() => {
        chooseTheme(next)
        setTheme(next)
      }}
    >
      <Icon name="moon" />
      <Icon name="sun" />
    </button>
  )
}

const languageNames = Object.keys(languages) as LanguageName[]

function LanguagePicker() {
  return (
    <Picker
      className="icon-button language"
      label={t('Language')}
      value={useLanguage()}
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
    <a className="github" href={REPO} aria-label={count ? t('GitHub {0} stars, Sheet source code', count) : t('Sheet on GitHub')}>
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
  ['import', 'layers', 'Import designs'],
  ['agents', 'agent', 'Connect an agent'],
  ['review', 'comment', 'Review edits'],
  ['play', 'play', 'Play a prototype'],
  ['export', 'code', 'Export code'],
  ['faq', 'book', 'FAQ'],
] as const

function Header({ onDownload }: { onDownload: () => void }) {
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
            event.currentTarget.open = false
            event.currentTarget.querySelector('summary')?.focus()
          }}
          onBlur={(event) => {
            if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) event.currentTarget.open = false
          }}
        >
          <summary><span>{t('Features')}</span><span>{t('Menu')}</span><Icon name="down" /></summary>
          <div className="section-links">
            {links.map(([id, icon, title]) => (
              <a key={id} href={`#${id}`} onClick={() => { if (menu.current) menu.current.open = false }}>
                <Icon name={icon} />{t(title)}
              </a>
            ))}
          </div>
        </details>
        <a href="#agents">{t('Agents')}</a>
        <a href="#faq">{t('FAQ')}</a>
        <GitHub />
        <Christmas />
        <LanguagePicker />
        <ThemeToggle />
        <button className="small-download" aria-haspopup="dialog" onClick={onDownload}>
          {t('Download')} <DownloadIcon />
        </button>
      </nav>
    </header>
  )
}

function DownloadButton({ onClick }: { onClick: () => void }) {
  return (
    <button className="button primary" aria-haspopup="dialog" onClick={onClick}>
      {platform ? <PlatformMark target={platform} /> : <DownloadIcon />}
      {platform ? t('Download for {0}', platform === 'macOS' ? 'Mac' : platform) : t('Download Sheet')}
    </button>
  )
}

function Closing({ onDownload }: { onDownload: () => void }) {
  return (
    <section className="closing" id="download">
      <img className="closing-art" loading="lazy" src="/art/murmur-type.webp" alt="" />
      <PaperPlane />
      <img className="closing-logo" src="/sheet.png?v=kit" width="80" height="80" alt="" />
      <h2>{t('Start with a blank Sheet.')}</h2>
      <p className="intro">{t('Free and open source. No account needed.')}</p>
      <DownloadButton onClick={onDownload} />
      <HomebrewInstall />
      <div id="platforms">
        <button className="platform-link" onClick={onDownload} aria-haspopup="dialog">{t('macOS, Windows & Linux')} <Icon name="next" /></button>
      </div>
    </section>
  )
}

export function App() {
  useLanguage()
  const [downloading, setDownloading] = useState(false)
  const [agent, setAgent] = useState<Agent>('Claude Code')
  const open = () => setDownloading(true)

  useEffect(() => {
    function redirectGuide() {
      const legacy = location.pathname.match(/^\/features\/(import|play|review)\/?$/)
      const target = legacy?.[1] ?? (location.hash === '#guides' ? 'import' : null)
      if (!target) return
      history.replaceState(null, '', `/${location.search}#${target}`)
      document.getElementById(target)?.scrollIntoView({ behavior: 'instant' })
    }
    redirectGuide()
    window.addEventListener('hashchange', redirectGuide)
    return () => window.removeEventListener('hashchange', redirectGuide)
  }, [])

  return (
    <>
      <a href="#main" className="skip">{t('Skip to content')}</a>
      <Header onDownload={open} />
      <main id="main">
        <Showcase download={<DownloadButton onClick={open} />} agent={agent} />
        <div id="features">
          <ImportDesign />
          <Agents active={agent} select={setAgent} />
          <Review agent={agent} />
          <Prototype />
          <Handoff />
        </div>
        <Questions />
        <Credits />
        <Closing onDownload={open} />
      </main>
      {downloading && <DownloadDialog initial={platform ?? 'macOS'} onClose={() => setDownloading(false)} />}
    </>
  )
}
