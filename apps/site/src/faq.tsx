import { useLayoutEffect, useState } from 'react'
import { motion, useReducedMotion } from 'motion/react'
import { REPO, RELEASES } from './download'
import './faq.css'

const questions = [
  {
    id: 'price',
    title: 'Is Sheet free?',
    answer: <>Yes. Sheet is open source under the <a href={`${REPO}/blob/main/LICENSE`}>MIT license</a>. You don’t need an account or a subscription. If you connect a paid agent, its usual charges still apply.</>,
  },
  {
    id: 'without-ai',
    title: 'Can I design without an AI agent?',
    answer: 'Yes. Draw frames, arrange layers with flexbox or grid, and edit the CSS yourself. You can build and test a prototype without connecting an agent.',
  },
  {
    id: 'storage',
    title: 'Where are my designs saved?',
    answer: 'On your computer. Sheet stores your designs in a SQLite database and keeps your assets in a folder next to it. Back them up together. If you use an agent, its provider’s data policies apply to what you share with it.',
  },
  {
    id: 'setup',
    title: 'Can I connect an agent without a terminal?',
    answer: <>Open <strong>Settings → Agents</strong> in Sheet and choose <strong>Connect</strong> next to your agent. Restart the agent and leave Sheet open while you work.</>,
  },
  {
    id: 'undo',
    title: 'Can I undo an agent’s changes?',
    answer: <>Yes. Undo an agent’s edits just as you would your own. To keep a version you can return to, choose <strong>Commit</strong> and give it a name. You’ll find it in <strong>History</strong>.</>,
  },
  {
    id: 'components',
    title: 'Can I use my own React components?',
    answer: <>In <strong>Components</strong>, select <strong>+ → Paste JSX or TSX</strong>. Sheet turns supported markup into editable layers without running your JavaScript. If your component uses hooks or event handlers, paste just the part that renders the interface.</>,
  },
  {
    id: 'formats',
    title: 'Which formats can I export?',
    answer: 'Export a page or a selection as React (JSX or TSX) or HTML with CSS or Tailwind. Choose PNG or JPG for a still image, or JSON for the whole document. Your original stays editable in Sheet.',
  },
  {
    id: 'install',
    title: 'How do I get the editor shown here?',
    answer: <>This site previews the native editor. <a href={`${REPO}#run-from-source`}>Run Sheet from source</a> to try the newest features, or download the <a href={`${RELEASES}/latest`}>latest release</a> for your operating system.</>,
  },
]

function linkedQuestion() {
  return questions.find(({ id }) => location.hash === `#faq-${id}`)?.id
}

export function Questions() {
  const [open, setOpen] = useState<string | undefined>(() => linkedQuestion() ?? 'price')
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
      <h2 id="faq-title">Frequently asked questions</h2>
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
                  aria-expanded={expanded}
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
                  {title}
                  <span className="question-toggle" aria-hidden="true" />
                </button>
              </h3>
              <div className="answer" id={`answer-${id}`} inert={!expanded}>
                <div>
                  <p>{answer}</p>
                </div>
              </div>
            </div>
          )
        })}
      </div>
    </section>
  )
}
