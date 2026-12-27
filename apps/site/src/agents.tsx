import { CopyButton } from './copy-button'
import { t } from './i18n'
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
  return (
    <section className="agents" id="agents" aria-labelledby="agents-title">
      <div className="agent-setup">
        <div>
          <h2 id="agents-title">{t('Connect your agent.')}</h2>
          <p className="description">
            {t('These commands use HTTP. For on-demand access, choose Stdio in Sheet’s Settings → Agents. Click “Set up” or “Use stdio” next to your agent, then restart it.')}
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
            {active === 'Grok Build' && <a className="copy-button" href={grokBuildLink}>{t('Open in Grok Build')} <Icon name="external" /></a>}
            <CopyButton key={active} text={command} label={t('Copy command')} />
          </div>
          <div className="connection-body">
            <pre key={active}><code>{command}</code></pre>
          </div>
          <p className="connection-tip" aria-live="polite">
            <span key={active}>
              {t(active === 'VS Code' ? 'Run this in Bash or PowerShell, then restart {0}.' : 'Run this in your terminal, then restart {0}.', client)}
            </span>
          </p>
        </div>
      </div>
    </section>
  )
}
