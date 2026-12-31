import { REPO } from './download'
import { rich, t, type Message } from './i18n'
import { guides } from './pages'
import { playSound } from './sounds'
import { Icon } from './icons'
import { competitors, Product, type Competitor } from './products'
import { Sticker } from './sticker'
import './comparison.css'

// Keep these entries paired with the vendor references below. Figma’s quota
// is for metered reads, not writes, and Paper counts all MCP tool calls.
const rows = [
  ['Editor license', 'Open source (MIT)', 'Proprietary', 'Proprietary'],
  ['Plans', 'Free, no seats to buy', 'Free + paid seats', 'Free + paid seats'],
  ['Design files', 'Local files + Git', 'Figma cloud', 'Paper workspace'],
  ['Desktop apps', 'macOS, Windows & Linux', 'macOS & Windows', 'macOS, Windows & Linux'],
  ['MCP on the free plan', 'No Sheet quota', 'Up to 20 reads/month', '100 calls/week'],
] as const satisfies readonly (readonly [Message, Message, Message, Message])[]

const sources = [
  ['Sheet', REPO, `${REPO}/blob/main/LICENSE`, `${REPO}/blob/main/docs/git.md`, `${REPO}/blob/main/docs/mcp-and-agents.md`],
  ['Figma', 'https://www.figma.com/pricing/', 'https://www.figma.com/legal/tos/', 'https://help.figma.com/hc/en-us/articles/5601429983767-Guide-to-the-Figma-desktop-app', 'https://developers.figma.com/docs/figma-mcp-server/rate-limits-access/'],
  ['Paper', 'https://paper.design/pricing', 'https://paper.design/legal/tos', 'https://paper.design/downloads', 'https://paper.design/docs/mcp'],
] as const

export function Comparison({ other, select }: { other: Competitor; select: (name: Competitor) => void }) {
  return (
    <section className="comparison" id="compare" aria-labelledby="comparison-title">
      <div className="compare-heading">
        <Sticker name="inspector" />
        <div>
          <h2 className="section-title" id="comparison-title">
            {rich('Why switch to <em>Sheet?</em>', { em: text => <em>{text}</em> })}
          </h2>
          <p className="description">{t('Open your laptop, even offline, and start drawing. Your files stay on your machine. No login, subscription, or seat to manage.')}</p>
        </div>
      </div>
      <div className="compare-picker" role="group" aria-label={t('Compare Sheet with')}>
        {competitors.map(name => (
          <button key={name} onClick={() => select(name)} aria-pressed={name === other}>
            <Product name={name} />
          </button>
        ))}
      </div>
      <table aria-labelledby="comparison-title" data-compare={other}>
        <thead>
          <tr>
            <td />
            <th scope="col"><Product name="Sheet" /></th>
            {competitors.map(name => (
              <th key={name} scope="col">
                <a href="#import" onClick={() => select(name)} title={t('Show {0} import', name)}>
                  <Product name={name} />
                </a>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map(([label, ...cells]) => (
            <tr key={label}>
              <th scope="row">{t(label)}</th>
              {cells.map((entry, i) => <td key={i}>{t(entry)}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="compare-notes">
        <p>{t('Your AI provider’s fees and limits still apply. Figma exempts some tools, including writes.')}</p>
        <details onToggle={event => playSound(event.currentTarget.open ? 'open' : 'close')}>
          <summary>{t('Sources')} <Icon name="down" /></summary>
          <p>{t('Checked December 2026')}</p>
          {sources.map(([name, plans, license, product, mcp]) => (
            <div key={name}>
              <b>{name}</b>
              <a href={plans}>{t('Plans')}</a>
              <a href={license}>{t('License')}</a>
              <a href={product}>{t(name === 'Sheet' ? 'Git history' : 'Desktop apps')}</a>
              <a href={mcp}>MCP</a>
            </div>
          ))}
          <a href="https://help.figma.com/hc/en-us/articles/360040328553-What-can-I-do-offline-in-Figma">{t('Figma cloud')}</a>
        </details>
      </div>
      <nav className="guide-links" aria-label={t('Sheet guides in English')}>
        {Object.values(guides).map(({ path, label }) => (
          <a className="text-link" key={path} href={path} hrefLang="en">{t(label)} <Icon name="arrow" /></a>
        ))}
      </nav>
    </section>
  )
}
