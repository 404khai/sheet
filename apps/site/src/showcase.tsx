import { useEffect, useRef, useState, type ReactNode } from 'react'
import { motion, useReducedMotion, useSpring } from 'motion/react'
import chromeStore from '../../native/apps/sheet/icons/chrome-web-store.svg?inline'
import { WEB_CAPTURE } from './download'
import { Editor } from './editor'
import { t } from './i18n'
import { Icon, type IconName } from './icons'
import { HomebrewInstall } from './install-command'
import type { Agent } from './marks'
import { Sticker } from './sticker'
import { SponsorButton } from './sponsor'
import './editor.css'

const scenes = [
  {
    id: 'Design', icon: 'cursor',
    text: 'Drag the title to move it. Each layer is a web element with its own CSS.',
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

function Hero({ children }: { children: ReactNode }) {
  const face = useRef<HTMLSpanElement>(null)
  const reduce = useReducedMotion()
  const x = useSpring(0, { stiffness: 320, damping: 22 })
  const y = useSpring(0, { stiffness: 320, damping: 22 })
  return (
    <div
      className="hero"
      onPointerMove={(event) => {
        if (reduce || !face.current) return
        const box = face.current.getBoundingClientRect()
        const dx = event.clientX - box.left - box.width / 2
        const dy = event.clientY - box.top - box.height / 2
        const distance = Math.max(90, Math.hypot(dx, dy))
        x.set(dx / distance * box.width * .065)
        y.set(dy / distance * box.height * .08)
      }}
      onPointerLeave={() => { x.set(0); y.set(0) }}
    >
      <SponsorButton />
      <h1 id="site-heading">
        <span>{t('Design#hero')}<Sticker name="pointer">
          <svg className="click-lines" viewBox="0 0 40 24" fill="none" stroke="currentColor" strokeWidth="3.2" strokeLinecap="round">
            <path d="M10 18 2 13M19 11 17 2M30 14 36 7" />
          </svg>
        </Sticker>{t(' with your#hero')}</span>{' '}
        <span>{t('coding agent.#hero')}<Sticker name="chat">
          <span ref={face} className="eyes">
            <motion.span className="eyes" style={{ x, y }}>
              <img src="/art/stickers/eye.webp" alt="" /><img src="/art/stickers/eye.webp" alt="" />
            </motion.span>
          </span>
        </Sticker></span>
      </h1>
      <p className="intro">
        {t('Sheet is an open-source canvas for designing interfaces. Ask your agent for a layout, then edit every layer by hand.')}
      </p>
      <div className="actions">{children}</div>
      <HomebrewInstall />
    </div>
  )
}

export function Showcase({ download, agent }: { download: ReactNode; agent: Agent }) {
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
      <div className="sky" aria-hidden="true" />
      <Hero>
        {download}
        <a className="button secondary" href={WEB_CAPTURE}>
          <img src={chromeStore} width="22" height="22" alt="" />
          {t('Install Chrome extension')}
        </a>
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
