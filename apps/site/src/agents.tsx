import { CopyButton } from './copy-button'
import { rich, t } from './i18n'
import { Icon } from './icons'
import { AgentMark, type Agent } from './marks'
import { Picker } from './picker'
import './agents.css'

const url = 'http://127.0.0.1:4100/mcp'
const cursorLink = `cursor://anysphere.cursor-deeplink/mcp/install?name=sheet&config=${encodeURIComponent(btoa(JSON.stringify({ url })))}`
const commands = {
  'Claude Code': `claude mcp add --transport http --scope user sheet ${url}`,
  Codex: `codex mcp add sheet --url ${url}`,
  Cursor: null,
  OpenCode: `opencode mcp add sheet --global --url ${url}`,
  'GitHub Copilot': `copilot mcp add --transport http sheet ${url}`,
  'VS Code': `code --add-mcp '${JSON.stringify({ name: 'sheet', type: 'http', url })}'`,
  Antigravity: `agy mcp add --type http sheet ${url}`,
  Pi: `pi mcp add sheet --url ${url}`,
} satisfies Record<Agent, string | null>

const clients = Object.keys(commands) as Agent[]

export function Agents({ active, select }: { active: Agent; select: (agent: Agent) => void }) {
  const command = commands[active]
  const client = active === 'GitHub Copilot' ? 'Copilot CLI' : active
  return (
    <section className="agents" id="agents" aria-labelledby="agents-title">
      <div className="agent-setup">
        <div>
          <h2 id="agents-title">{t('Connect your agent.')}</h2>
          <p className="description">
            {t('Choose the tool you already use. Once connected, your agent can read and edit layers while Sheet is open.')}
          </p>
          <div className="clients" role="group" aria-label={t('Supported agents')}>
            {clients.map((name) => (
              <button
                key={name}
                aria-label={name}
                aria-pressed={active === name}
                data-client={name}
                onClick={() => select(name)}
              >
                <AgentMark name={name} />
              </button>
            ))}
          </div>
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
              icon={(name) => <AgentMark key={name} name={name} />}
            />
            {command
              ? <CopyButton key={active} text={command} label={t('Copy command')} />
              : <a className="copy-button" href={cursorLink}>{t('Open in Cursor')} <Icon name="external" /></a>}
          </div>
          <div className="connection-body">
            {command
              ? <pre key={active}><code>{command}</code></pre>
              : <p>{rich('Or open <b>Settings → Agents</b> in Sheet and choose <b>Connect</b> next to Cursor.')}</p>}
          </div>
          <p className="connection-tip" aria-live="polite">
            <span key={active}>
              {command
                ? t(active === 'VS Code' ? 'Run this in Bash or PowerShell, then restart {0}.' : 'Run this in your terminal, then restart {0}.', client)
                : t('Restart Cursor after connecting to use Sheet’s tools.')}
            </span>
          </p>
        </div>
      </div>
    </section>
  )
}
