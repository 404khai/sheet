import assert from 'node:assert/strict'
import { test } from 'node:test'
import { build } from 'vite'
import { guides, homePaths, origin } from './pages.ts'

// Exercise Vite's production HTML transform without a GitHub request or a
// dependency on an existing dist directory.
const { output } = await build({ mode: 'test', logLevel: 'error', build: { write: false } })
const assets = new Map(output.filter(file => file.type === 'asset').map(file => [file.fileName, file.source]))
const home = path => assets.get(path.slice(1) + 'index.html')
const paths = [...Object.values(homePaths), ...Object.values(guides).map(guide => guide.path)]

test('the sitemap lists every canonical HTML page once and robots advertises it', () => {
  const robots = assets.get('robots.txt')
  assert.match(robots, /User-agent: \*\nAllow: \/\nDisallow: \/api\/\n/)
  assert.ok(robots.includes(`Sitemap: ${origin}/sitemap.xml`))
  const urls = Array.from(assets.get('sitemap.xml').matchAll(/<loc>(.*?)<\/loc>/g), m => m[1])
  assert.deepEqual(urls.sort(), paths.map(path => origin + path).sort())
  assert.match(assets.get('404.html'), /name="robots" content="noindex"/)
})

test('every page has unique metadata, a readable body and matching structured data', () => {
  const titles = new Set()
  const descriptions = new Set()
  for (const path of paths) {
    const html = home(path)
    assert.equal(html.match(/<h1[ >]/g)?.length, 1, path)
    assert.equal(html.match(/rel="canonical"/g)?.length, 1, path)
    assert.ok(html.includes(`rel="canonical" href="${origin}${path}"`))
    assert.ok(html.includes(`property="og:url" content="${origin}${path}"`))
    assert.doesNotMatch(html, /name="robots" content="noindex/)
    const graph = JSON.parse(html.match(/<script type="application\/ld\+json">(.*?)<\/script>/)[1])['@graph']
    const page = graph.find(node => node['@type'] === 'WebPage')
    assert.equal(page.url, origin + path)
    assert.ok(html.includes(`<title>${page.name}</title>`))
    assert.ok(html.includes(`name="description" content="${page.description}"`))
    titles.add(page.name)
    descriptions.add(page.description)
    const software = graph.find(node => node['@type'] === 'SoftwareApplication')
    assert.equal(software.offers.price, 0)
    assert.equal(page.about['@id'], software['@id'])
  }
  assert.equal(titles.size, paths.length)
  assert.equal(descriptions.size, paths.length)
})

test('localized pages link to each other, expose the FAQ and reference working guides', () => {
  for (const [lang, path] of Object.entries(homePaths)) {
    const html = home(path)
    assert.ok(html.includes(`<html lang="${lang}">`))
    assert.ok(html.includes('id="faq-about"'))
    assert.ok(html.includes('id="compare"'))
    assert.ok(html.includes('<script type="module"'))
    for (const [code, relative] of Object.entries({ ...homePaths, 'x-default': '/' })) {
      assert.ok(html.toLowerCase().includes(`hreflang="${code.toLowerCase()}" href="${origin}${relative}"`))
    }
    for (const guide of Object.values(guides)) assert.ok(html.includes(`href="${guide.path}"`))
  }
  for (const { path } of Object.values(guides)) {
    const html = home(path)
    assert.match(html, /<article>.*<h2>/)
    assert.doesNotMatch(html, /<script type="module"|modulepreload/)
    const image = html.match(/<meta property="og:image" content="([^"]+)"/)[1]
    assert.ok(assets.has(new URL(image).pathname.slice(1)), image)
    assert.ok(assets.get('llms.txt').includes(origin + path))
  }
  assert.ok(home(guides.figma.path).includes('better than Figma'))
  assert.ok(home(guides.paper.path).includes('better than Paper'))
})

test('the sponsor preview keeps all pages out of search', async () => {
  const { renderSite } = await import('../dist-ssr/prerender.js')
  const files = renderSite('<title>Sheet</title><div id="root"></div>', true)
  assert.ok(!('sitemap.xml' in files))
  for (const html of Object.values(files)) assert.match(html, /name="robots" content="noindex/)
})
