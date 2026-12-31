import { useLayoutEffect, useState } from 'react'
import { motion, useReducedMotion } from 'motion/react'
import { REPO, RELEASES, WEB_EDITOR } from './download'
import { rich, t, type Message } from './i18n'
import { useHydrated } from './playback'
import { playSound } from './sounds'
import { Icon } from './icons'
import { Sticker } from './sticker'
import './faq.css'

export const questions: { id: string; title: Message; answer: Message }[] = [
  {
    id: 'about',
    title: 'What is Sheet?',
    answer: 'Sheet is a free, open-source UI design tool for macOS, Windows and Linux. Design and prototype offline, keep files in Git, or connect an AI agent through the built-in Model Context Protocol (MCP) server.',
  },
  {
    id: 'price',
    title: 'Is Sheet free?',
    answer: 'Yes. Sheet is open source under the <license>MIT license</license>. You don’t need an account or a subscription. If you connect a paid agent, its usual charges still apply.',
  },
  {
    id: 'imports',
    title: 'Can I move my work from Figma or Paper?',
    answer: 'Yes. Open a .fig file, import a Figma link with a personal access token, or use a public Paper link. You can also paste selected layers. Check the <imports>import report</imports> for anything Sheet approximated or left out.',
  },
  {
    id: 'without-ai',
    title: 'Can I design without an AI agent?',
    answer: 'Yes. Draw frames, arrange layers with flexbox or grid, and edit the CSS yourself. You can build and test a prototype without connecting an agent.',
  },
  {
    id: 'storage',
    title: 'Where are my designs saved?',
    answer: 'On your computer. Library designs and assets are stored locally. In a <projects>project folder</projects>, Sheet also writes readable files under designs/. Cloud sync is optional when pairing a browser.',
  },
  {
    id: 'browser',
    title: 'Can I use Sheet in a browser?',
    answer: 'Choose <b>Pair</b> in the desktop app and enter the one-time code in the <web>web editor</web>. Pair only a browser you trust. It can edit your whole library. To let someone view a single design, use a <sharing>public link</sharing> instead.',
  },
  {
    id: 'setup',
    title: 'Can I connect an agent without a terminal?',
    answer: 'In <b>Settings → Agents</b>, choose <b>HTTP endpoint</b> or <b>Stdio</b>. Next to your agent, click <b>Set up</b>, <b>Use stdio</b>, or <b>Use HTTP</b>, then restart the agent. Stdio works with Sheet closed and the background server off.',
  },
  {
    id: 'undo',
    title: 'Can I undo an agent’s changes?',
    answer: 'Yes. Undo an agent’s edits just as you would your own. Keep designs in your repository and every Git commit is a version you can return to from <b>History</b>.',
  },
  {
    id: 'components',
    title: 'Can I use my own React components?',
    answer: 'In <b>Components</b>, select <b>+ → Paste JSX or TSX</b>. Sheet turns supported markup into editable layers without running your JavaScript. If your component uses hooks or event handlers, paste just the part that renders the interface.',
  },
  {
    id: 'libraries',
    title: 'Can I build a component library?',
    answer: 'Yes. Make components with props, slots, and variants. Save your own library or bring in <kits>shadcn/ui and other registries</kits>. Shared CSS variables let you switch a whole design between themes.',
  },
  {
    id: 'formats',
    title: 'Which formats can I export?',
    answer: 'Export PNG, JPG, WebP, SVG, PDF, HTML, or JSON. Save a Three.js scene as TypeScript or a mobile screen as an Expo project. Agents can also export React and Tailwind. <exports>See all formats</exports>.',
  },
  {
    id: 'install',
    title: 'How do I get the editor shown here?',
    answer: 'This site previews the native editor. <source>Run Sheet from source</source> to try the newest features, or download the <latest>latest release</latest> for your operating system.',
  },
]

const workflows = `${REPO}/blob/main/docs/workflows.md`
const links = {
  imports: (text: string) => <a href={`${workflows}#import-designs-and-html`}>{text}</a>,
  web: (text: string) => <a href={WEB_EDITOR}>{text}</a>,
  projects: (text: string) => <a href={`${REPO}/blob/main/docs/projects.md`}>{text}</a>,
  kits: (text: string) => <a href={`${workflows}#component-libraries`}>{text}</a>,
  sharing: (text: string) => <a href={`${workflows}#let-someone-view-a-design`}>{text}</a>,
  exports: (text: string) => <a href={`${workflows}#exports-and-hand-off-links`}>{text}</a>,
  license: (text: string) => <a href={`${REPO}/blob/main/LICENSE`}>{text}</a>,
  source: (text: string) => <a href={`${REPO}#run-from-source`}>{text}</a>,
  latest: (text: string) => <a href={`${RELEASES}/latest`}>{text}</a>,
}

function linkedQuestion() {
  return questions.find(({ id }) => location.hash === `#faq-${id}`)?.id
}

export function Questions() {
  const ready = useHydrated()
  const [open, setOpen] = useState<string | undefined>('about')
  const [hovered, setHovered] = useState<string>()
  const reduce = useReducedMotion()

  useLayoutEffect(() => {
    let frame = 0
    function showLinkedAnswer() {
      const id = linkedQuestion()
      if (!id) return
      setOpen(id)
      document.getElementById(`faq-${id}`)?.scrollIntoView({ block: 'center', behavior: 'instant' })
    }
    function restoreAnswer(event: PageTransitionEvent) {
      if (!event.persisted && linkedQuestion()) frame = requestAnimationFrame(showLinkedAnswer)
    }
    showLinkedAnswer()
    window.addEventListener('pageshow', restoreAnswer)
    window.addEventListener('hashchange', showLinkedAnswer)
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('pageshow', restoreAnswer)
      window.removeEventListener('hashchange', showLinkedAnswer)
    }
  }, [])

  return (
    <section className="questions" id="faq" aria-labelledby="faq-title">
      <div className="faq-heading">
        <Sticker name="questions" />
        <h2 className="section-title" id="faq-title">{rich('Still <em>curious?</em>', { em: text => <em>{text}</em> })}</h2>
        <a className="text-link" href={`${REPO}/tree/main/docs`}>{t('Read the docs')} <Icon name="arrow" /></a>
      </div>
      <div className="faq-list" onPointerLeave={() => setHovered(undefined)}>
        {questions.map(({ id, title, answer }, index) => {
          const expanded = id === open
          return (
            <div
              key={id}
              id={`faq-${id}`}
              className="faq-item"
              data-open={expanded}
              onPointerEnter={(event) => { if (event.pointerType === 'mouse') setHovered(id) }}
              onKeyDown={(event) => {
                if (event.key === 'Escape' && expanded) {
                  playSound('close')
                  setOpen(undefined)
                  event.currentTarget.querySelector('button')?.focus({ preventScroll: true })
                }
              }}
            >
              {hovered === id && !expanded && (
                <motion.div
                  className="faq-highlight"
                  layoutId="faq-highlight"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  transition={{ duration: reduce ? 0 : 0.16, ease: [0.2, 0.8, 0.25, 1] }}
                />
              )}
              <h3>
                <button
                  className="question"
                  data-ruido={expanded ? 'close' : 'open'}
                  aria-expanded={ready ? expanded : undefined}
                  aria-controls={`answer-${id}`}
                  onClick={() => setOpen(expanded ? undefined : id)}
                  onKeyDown={(event) => {
                    const count = questions.length
                    const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: count - 1 }[event.key]
                    if (next === undefined) return
                    event.preventDefault()
                    document.getElementById(`faq-${questions[(next + count) % count].id}`)?.querySelector('button')?.focus()
                  }}
                >
                  {t(title)}
                  <span className="question-toggle" aria-hidden="true" />
                </button>
              </h3>
              <div className="answer" id={`answer-${id}`} inert={ready && !expanded}>
                <div>
                  <p>{rich(answer, links)}</p>
                </div>
              </div>
            </div>
          )
        })}
      </div>
    </section>
  )
}
