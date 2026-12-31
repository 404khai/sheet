import { renderToStaticMarkup, renderToString } from 'react-dom/server'
import { App } from './app'
import { platforms, RELEASES, REPO } from './download'
import { questions } from './faq'
import { articles, Guide } from './guides'
import { setPageLanguage, t } from './i18n'
import { guides, homeDescription, homePaths, homeTitle, languages, origin, type GuideId, type Language } from './pages'

const locales = { en: 'en_US', ko: 'ko_KR', ja: 'ja_JP', 'zh-Hans': 'zh_CN' }
const ids = Object.keys(guides) as GuideId[]
const translations = Object.values(languages)
const website = { '@type': 'WebSite', '@id': origin + '/#website', name: 'Sheet', url: origin + '/' }
const software = {
  '@type': 'SoftwareApplication', '@id': origin + '/#software', name: 'Sheet', url: origin + '/',
  applicationCategory: 'DesignApplication', operatingSystem: platforms.join(', '),
  license: `${REPO}/blob/main/LICENSE`, isAccessibleForFree: true, downloadUrl: `${RELEASES}/latest`,
  offers: { '@type': 'Offer', price: 0, priceCurrency: 'USD' },
  sameAs: REPO, image: origin + '/sheet.png', screenshot: origin + '/social-freely.jpg',
}

function Head({ lang, guide, preview }: { lang: Language; guide?: GuideId; preview: boolean }) {
  const article = guide && articles[guide]
  const title = article?.title ?? t(homeTitle)
  const description = article?.description ?? t(homeDescription)
  const url = origin + (guide ? guides[guide].path : homePaths[lang])
  const image = article?.image ?? {
    src: '/social-freely.jpg', width: 1200, height: 630,
    alt: t('Sheet’s design editor with a selected title on an illustrated cover of the Dolomites.'),
  }
  const page = {
    '@type': 'WebPage', '@id': url + '#page', url, name: title, description, inLanguage: lang,
    isPartOf: { '@id': website['@id'] }, about: { '@id': software['@id'] },
    mainEntity: article ? {
      '@type': 'TechArticle', headline: article.heading, description: article.intro,
      image: origin + image.src, inLanguage: lang, about: { '@id': software['@id'] },
    } : { '@id': software['@id'] },
    hasPart: guide ? undefined : questions.map(({ id, title, answer }) => ({
      '@type': 'Question', '@id': url + '#faq-' + id, name: t(title),
      acceptedAnswer: { '@type': 'Answer', text: t(answer).replace(/<\/?\w+>/g, '') },
    })),
    breadcrumb: guide && {
      '@type': 'BreadcrumbList', itemListElement: [
        { '@type': 'ListItem', position: 1, name: 'Sheet', item: website.url },
        { '@type': 'ListItem', position: 2, name: guides[guide].label, item: url },
      ],
    },
  }
  const data = { '@context': 'https://schema.org', '@graph': [website, page, { ...software, description: t(homeDescription) }] }

  return <>
    <title>{title}</title>
    <meta name="description" content={description} />
    <meta name="robots" content={preview ? 'noindex, nofollow' : 'index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1'} />
    <link rel="canonical" href={url} />
    {!guide && <>
      {translations.map(id => <link key={id} rel="alternate" hrefLang={id} href={origin + homePaths[id]} />)}
      <link rel="alternate" hrefLang="x-default" href={website.url} />
      {translations.filter(id => id !== lang).map(id => <meta key={id} property="og:locale:alternate" content={locales[id]} />)}
      <link rel="preload" as="image" href="/art/journal/summer.webp" fetchPriority="high" />
      <link rel="preload" as="font" type="font/woff2" href="/fonts/Fraunces-Italic.woff2" crossOrigin="anonymous" />
    </>}
    <meta property="og:site_name" content="Sheet" />
    <meta property="og:type" content={guide ? 'article' : 'website'} />
    <meta property="og:locale" content={locales[lang]} />
    <meta property="og:url" content={url} />
    <meta property="og:title" content={title} />
    <meta property="og:description" content={description} />
    <meta property="og:image" content={origin + image.src} />
    <meta property="og:image:type" content={guide ? 'image/png' : 'image/jpeg'} />
    <meta property="og:image:alt" content={image.alt} />
    <meta property="og:image:width" content={String(image.width)} />
    <meta property="og:image:height" content={String(image.height)} />
    <meta name="twitter:card" content="summary_large_image" />
    <meta name="twitter:title" content={title} />
    <meta name="twitter:description" content={description} />
    <meta name="twitter:image" content={origin + image.src} />
    <meta name="twitter:image:alt" content={image.alt} />
    <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(data).replaceAll('<', '\\u003c') }} />
  </>
}

// Use the actual Vite HTML entry so every page keeps the hashed CSS, theme
// and analytics. Only the interactive home pages need the React runtime.
export function renderSite(template: string, preview: boolean) {
  const files: Record<string, string> = {}
  const paths: string[] = []
  const staticTemplate = template
    .replace(/<script type="module"[^>]*><\/script>/g, '')
    .replace(/<link rel="modulepreload"[^>]*>/g, '')

  function add(lang: Language, guide?: GuideId) {
    setPageLanguage(lang)
    const path = guide ? guides[guide].path : homePaths[lang]
    const head = renderToStaticMarkup(<Head lang={lang} guide={guide} preview={preview} />)
    const content = guide ? renderToStaticMarkup(<Guide id={guide} />) : renderToString(<App />)
    paths.push(path)
    files[path.slice(1) + 'index.html'] = (guide ? staticTemplate : template)
      .replace('<html lang="en">', `<html lang="${lang}">`)
      .replace('<title>Sheet</title>', () => head)
      .replace('<div id="root"></div>', () => `<div id="root">${content}</div>`)
  }

  for (const lang of translations) add(lang)
  for (const id of ids) add('en', id)
  files['404.html'] = staticTemplate
    .replace('<title>Sheet</title>', '<title>Page not found | Sheet</title><meta name="robots" content="noindex">')
    .replace('<div id="root"></div>', '<main class="guide"><h1>Page not found</h1><a class="button primary" href="/">Back to Sheet</a></main>')

  if (!preview) {
    files['robots.txt'] = `User-agent: *
Allow: /
Disallow: /api/

Sitemap: ${origin}/sitemap.xml
`
    files['sitemap.xml'] = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${paths.map(path => `  <url><loc>${origin}${path}</loc></url>`).join('\n')}
</urlset>
`
    files['llms.txt'] = `# Sheet

> Sheet is a free, MIT-licensed desktop UI design tool for macOS, Windows and Linux. It works offline without an account. Designs stay local by default. AI agents are optional.

## Guides

- [Sheet](${website.url}): Editor demo, comparisons, supported imports, exports and FAQs.
${ids.map(id => `- [${articles[id].heading}](${origin}${guides[id].path}): ${articles[id].description}`).join('\n')}

## Reference

- [Source and license](${REPO})
- [Desktop downloads](${RELEASES}/latest)
- [Import and export formats](${REPO}/blob/main/docs/workflows.md)
- [MCP configuration](${REPO}/blob/main/docs/mcp-and-agents.md)
- [Project files](${REPO}/blob/main/docs/projects.md)
- [Git and visual review](${REPO}/blob/main/docs/git.md)
`
  }
  return files
}
