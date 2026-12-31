import { Command } from './code'
import { CopyButton } from './copy-button'
import { useRef, useState } from 'react'
import { motion, useReducedMotion, useSpring } from 'motion/react'
import { REPO } from './download'
import { rich, t } from './i18n'
import { Sticker } from './sticker'
import { Icon } from './icons'
import { AgentMark, type Agent } from './marks'
import { Picker } from './picker'
import './agents.css'

const url = 'http://127.0.0.1:4100/mcp'
// Grok Build's app was Cursor, and still opens Cursor's links.
const grokBuildLink = `cursor://anysphere.cursor-deeplink/mcp/install?name=sheet&config=${encodeURIComponent(btoa(JSON.stringify({ url })))}`
const commands = {
  'Claude Code': `claude mcp add --transport http --scope user sheet ${url}`,
  Codex: `codex mcp add sheet --url ${url}`,
  'Grok Build': `grok mcp add --transport http sheet ${url}`,
  OpenCode: `opencode mcp add sheet --global --url ${url}`,
  'GitHub Copilot': `copilot mcp add --transport http sheet ${url}`,
  'VS Code': `code --add-mcp '${JSON.stringify({ name: 'sheet', type: 'http', url })}'`,
  Antigravity: `agy mcp add --type http sheet ${url}`,
  Pi: `pi mcp add sheet --url ${url}`,
  'Prime Agent': `prime-agent mcp add sheet --url '${url}?client=prime-agent'`,
} satisfies Record<Agent, string>

const clients = Object.keys(commands) as Agent[]

export function Agents({ active, select }: { active: Agent; select: (agent: Agent) => void }) {
  const command = commands[active]
  const client = active === 'GitHub Copilot' ? 'Copilot CLI' : active
  const [terminal, setTerminal] = useState(false)
  const face = useRef<HTMLSpanElement>(null)
  const reduce = useReducedMotion()
  const x = useSpring(0, { stiffness: 320, damping: 22 })
  const y = useSpring(0, { stiffness: 320, damping: 22 })

  return (
    <section
      className="agents"
      id="agents"
      aria-labelledby="agents-title"
      onPointerMove={event => {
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
      <div className="agent-heading">
        <Sticker name="pointer">
          <svg className="click-lines" viewBox="0 0 40 24" fill="none" stroke="currentColor" strokeWidth="3.2" strokeLinecap="round">
            <path d="M10 18 2 13M19 11 17 2M30 14 36 7" />
          </svg>
        </Sticker>
        <h2 className="section-title" id="agents-title">{rich('Your agent gets <em>a cursor.</em>', { em: text => <em>{text}</em> })}</h2>
        <Sticker name="chat">
          <span ref={face} className="eyes">
            <motion.span className="eyes" style={{ x, y }}>
              <img loading="lazy" src="/art/stickers/eye.webp" alt="" /><img loading="lazy" src="/art/stickers/eye.webp" alt="" />
            </motion.span>
          </span>
        </Sticker>
      </div>
      <p className="description">{t('Ask for a first draft, then move the headline yourself. You and your agent edit the same layers. You can undo any change.')}</p>
      <div className="clients" role="group" aria-label={t('Supported agents')}>
        {clients.map(name => (
          <button key={name} data-ruido={active === name ? undefined : 'tap'} aria-label={name} aria-pressed={active === name} data-client={name}
            onClick={() => select(name)}>
            <AgentMark name={name} />
          </button>
        ))}
      </div>
      <div className="connection">
        <div className="connection-bar">
          <Picker
            className="agent-picker"
            label={t('Choose agent')}
            value={active}
            displayValue={client}
            options={clients}
            onChange={select}
            icon={name => <AgentMark key={name} name={name} />}
          />
          <div className="setup-method" role="group" aria-label={t('Connection method')}>
            <button data-ruido={terminal ? 'off' : undefined} aria-pressed={!terminal} onClick={() => setTerminal(false)}>{t('In Sheet')}</button>
            <button data-ruido={terminal ? undefined : 'on'} aria-pressed={terminal} onClick={() => setTerminal(true)}>{t('Terminal')}</button>
          </div>
        </div>
        {terminal ? (
          <div className="connection-body">
            <Command key={active} text={command} />
            <div className="command-actions">
              <p className="connection-tip" aria-live="polite">
                {t(active === 'VS Code' ? 'Run this in Bash or PowerShell, then restart {0}.' : 'Run this in your terminal, then restart {0}.', client)}
              </p>
              <CopyButton key={active} text={command} label={t('Copy command')} />
            </div>
          </div>
        ) : (
          <div className="connection-help">
            <p>{rich('Open <b>Settings → Agents</b> and choose HTTP or Stdio. Click <b>Set up</b> beside your agent, then restart it.')}</p>
            <a className="text-link" href={`${REPO}/blob/main/docs/mcp-and-agents.md#connecting-supported-agents`}>
              {t('Read the MCP guide')} <Icon name="arrow" />
            </a>
          </div>
        )}
        {active === 'Grok Build' && <a className="copy-button" href={grokBuildLink}>{t('Open in Grok Build')} <Icon name="arrow" /></a>}
      </div>
    </section>
  )
}
