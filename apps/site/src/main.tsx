import { StrictMode } from 'react'
import { createRoot, hydrateRoot } from 'react-dom/client'
import { App } from './app'
import { applyLanguage } from './i18n'
import { guides, type GuideId } from './pages'
import './styles.css'
import './controls.css'
import './guides.css'

const root = document.getElementById('root')
if (!root) throw new Error('index.html is missing #root, so the page has nowhere to mount.')

// Published guides are static documents and load no app bundle.
const guide = import.meta.env.DEV && (Object.keys(guides) as GuideId[])
  .find(id => guides[id].path === location.pathname.replace(/\/?$/, '/'))
if (guide) {
  const { Guide, articles } = await import('./guides')
  document.title = articles[guide].title
  createRoot(root).render(<Guide id={guide} />)
} else if (applyLanguage()) {
  // The secondary typeface is only used in the demo and below the fold.
  // Don't block the first paint or load it on the static guides.
  const font = document.createElement('link')
  font.rel = 'stylesheet'
  font.href = 'https://api.fontshare.com/v2/css?f[]=satoshi@1&display=swap'
  document.head.append(font)

  const app = <StrictMode><App /></StrictMode>
  if (root.hasChildNodes()) hydrateRoot(root, app)
  else createRoot(root).render(app)
}
