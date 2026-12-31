import { useReducedMotion, useHydrated } from './playback'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { motion } from 'motion/react'
import { Editor } from './editor'
import { rich, t } from './i18n'
import { Icon, type IconName } from './icons'
import type { Agent } from './marks'
import { currentTheme } from './theme'
import { Product, type Competitor } from './products'
import { SponsorButton } from './sponsor'
import './editor.css'

const scenes = [
  {
    id: 'Design', icon: 'cursor',
    text: 'Drag the title to move it. Double-click to edit the text.',
  },
  {
    id: 'Review', icon: 'comment',
    text: 'Drag the divider to compare the summer cover with the winter one.',
  },
  {
    id: 'History', icon: 'history',
    text: 'Pick a commit to see the cover as it was.',
  },
  {
    id: 'Play', icon: 'play',
    text: 'Use the arrows to try the slideshow as a visitor would.',
  },
  {
    id: 'Export', icon: 'code',
    text: 'Copy the cover as React or HTML, including the position of your title.',
  },
] as const satisfies readonly { id: string; icon: IconName; text: string }[]

export type Scene = typeof scenes[number]['id']

const duration = 4800

type HeroActions = { onCompare: (name: Competitor) => void; onTheme: () => void }

function Hero({ children, onCompare, onTheme }: HeroActions & { children: ReactNode }) {
  const ready = useHydrated()
  return (
    <div className="hero">
      <div className="sky" aria-hidden="true" />
      <button className="sky-toggle" onClick={onTheme}
        aria-label={t(!ready || currentTheme() === 'light' ? 'Make it night' : 'Bring back the sun')}>
        <svg viewBox="0 0 120 120" aria-hidden="true">
          <path d="M22 6q0 12 10 12-10 0-10 12 0-12-10-12 10 0 10-12M95 84q0 14 12 14-12 0-12 14 0-14-12-14 12 0 12-14" />
        </svg>
      </button>
      <SponsorButton />
      <h1 id="site-heading">
        {rich('Design <em>freely.</em>', { em: (text) => (
          <em>{text}
            <svg className="flourish" viewBox="0 0 310 30" preserveAspectRatio="none" aria-hidden="true">
              <path d="M5 23C70 6 223-2 303 13C255 11 158 16 107 25" />
            </svg>
          </em>
        ) })}
      </h1>
      <p className="intro">
        {rich('Sheet is the free, open-source alternative to <figma>Figma</figma> and <paper>Paper</paper>.', {
          figma: () => <a href="#compare" onClick={() => onCompare('Figma')}><Product name="Figma" /></a>,
          paper: () => <a href="#compare" onClick={() => onCompare('Paper')}><Product name="Paper" /></a>,
        })}{' '}
        <span>{t('Design offline, work with AI agents, and track changes in Git.')}</span>
      </p>
      <div className="actions">{children}</div>
    </div>
  )
}

export function Showcase({ download, agent, ...actions }: HeroActions & { download: ReactNode; agent: Agent }) {
  const [scene, setScene] = useState<Scene>('Design')
  const [playing, setPlaying] = useState(false)
  const [visible, setVisible] = useState(false)
  const stage = useRef<HTMLElement>(null)
  const reduce = useReducedMotion()
  const active = scenes.findIndex((s) => s.id === scene)
  const live = playing && visible && !reduce

  useEffect(() => {
    const element = stage.current
    if (!element) return
    const observer = new IntersectionObserver(([entry]) => setVisible(entry.isIntersecting))
    observer.observe(element)
    const pause = () => { if (document.hidden) setPlaying(false) }
    document.addEventListener('visibilitychange', pause)
    return () => {
      observer.disconnect()
      document.removeEventListener('visibilitychange', pause)
    }
  }, [])

  useEffect(() => {
    if (!live) return
    const timer = window.setTimeout(() => {
      const next = scenes[active + 1]
      if (next) setScene(next.id)
      else setPlaying(false)
    }, duration)
    return () => window.clearTimeout(timer)
  }, [active, live])

  function select(next: Scene) {
    setPlaying(false)
    setScene(next)
  }

  function watch() {
    if (playing) return setPlaying(false)
    setScene('Design')
    setPlaying(!reduce)
    stage.current?.focus({ preventScroll: true })
    stage.current?.scrollIntoView({ behavior: reduce ? 'instant' : 'smooth', block: 'center' })
  }

  return (
    <section className="showcase" aria-labelledby="site-heading">
      <Hero {...actions}>
        {download}
        <button className="button primary" data-ruido={playing ? 'off' : 'start'} onClick={watch} aria-controls="demo">
          <Icon name={playing ? 'stop' : reduce ? 'cursor' : 'play'} />
          {t(playing ? 'Stop tour' : reduce ? 'Try the demo' : 'Watch demo')}
        </button>
      </Hero>
      <figure
        id="demo"
        ref={stage}
        tabIndex={-1}
        aria-label={t('Interactive Sheet preview')}
        onKeyDown={(event) => {
          if (event.key === 'Escape') select('Design')
        }}
      >
        <Editor scene={scene} select={select} playing={live} agent={agent} />
        <figcaption>
          <div className="chapters" role="group" aria-label={t('Explore Sheet')}>
            {scenes.map(({ id, icon }) => (
              <button
                key={id}
                data-ruido={id === scene ? undefined : 'select'}
                onClick={() => select(id)}
                aria-pressed={id === scene}
              >
                <Icon name={icon} />{t(id)}
                {id === scene && (
                  <motion.span
                    className="chapter-chip"
                    layoutId="active-chapter"
                    transition={{ duration: reduce ? 0 : 0.24, ease: [0.2, 0.8, 0.25, 1] }}
                  >
                    {live && <span className="progress" style={{ animationDuration: `${duration}ms` }} />}
                  </motion.span>
                )}
              </button>
            ))}
            {!reduce && (
              <button
                className="replay"
                data-ruido={playing ? 'off' : 'start'}
                aria-label={t(playing ? 'Stop tour' : 'Replay tour')}
                onClick={watch}
              >
                <Icon name={playing ? 'stop' : 'reset'} />
              </button>
            )}
          </div>
          <p aria-live={live ? 'off' : 'polite'}><span key={scene}>{t(scenes[active].text)}</span></p>
        </figcaption>
      </figure>
    </section>
  )
}
