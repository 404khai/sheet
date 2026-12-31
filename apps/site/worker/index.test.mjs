import assert from 'node:assert/strict'
import { test } from 'node:test'
import { build } from 'esbuild'
import { Miniflare, Response, convertV4MiniflareOptions } from 'miniflare'

const script = (await build({
  entryPoints: ['worker/index.ts'], bundle: true, write: false, format: 'esm', external: ['cloudflare:workers'],
})).outputFiles[0].text

test('legacy links and alternate page URLs redirect permanently without affecting the sponsors API', async t => {
  const mf = new Miniflare(convertV4MiniflareOptions({
    script, modules: true, compatibilityDate: '2026-10-01',
    durableObjects: { SPONSORS: { className: 'Sponsors', useSQLite: true } },
    ratelimits: { CHECKOUT_LIMIT: { namespace_id: '1002', simple: { limit: 10, period: 60 } } },
    serviceBindings: {
      ASSETS: request => new URL(request.url).pathname === '/unknown'
        ? new Response('missing', { status: 404 })
        : new Response('site'),
    },
  }))
  t.after(() => mf.dispose())
  const get = url => mf.dispatchFetch(url, { redirect: 'manual' })

  for (const path of ['/', '/social.jpg?v=editor', '//other.invalid/x', '/api/sponsorship']) {
    const response = await get('https://sheet.dipxsy.app' + path)
    assert.equal(response.status, 301)
    assert.equal(response.headers.get('location'), 'https://usesheet.xyz' + path)
  }
  assert.equal((await get('https://sheet.dipxsy.app/api/sponsors')).status, 200)
  const webhook = await mf.dispatchFetch('https://sheet.dipxsy.app/api/sponsors/webhook', { method: 'POST', redirect: 'manual' })
  assert.equal(webhook.status, 503) // Reached the sponsors code, which has no Dodo keys here.
  for (const host of ['sheet.dipxsy.app', 'usesheet.xyz']) {
    for (const [alias, target] of [
      ['/index.html', '/'], ['/ja/index.html', '/ja/'], ['/ko', '/ko/'],
      ['/figma-alternative', '/figma-alternative/'], ['/paper-alternative.html', '/paper-alternative/'],
    ]) {
      const response = await get(`https://${host}${alias}?ref=docs`)
      assert.equal(response.status, 301)
      assert.equal(response.headers.get('location'), `https://usesheet.xyz${target}?ref=docs`)
    }
    for (const name of ['import', 'play', 'review']) {
      const legacy = await get(`https://${host}/features/${name}/?ref=docs`)
      assert.equal(legacy.status, 301)
      assert.equal(legacy.headers.get('location'), `https://usesheet.xyz/?ref=docs#${name}`)
    }
  }
  assert.equal((await get('https://usesheet.xyz/unknown')).status, 404)
  for (const path of ['/', '/ja/', '/paper-alternative/', '/sitemap.xml', '/robots.txt']) {
    const page = await get('https://usesheet.xyz' + path)
    assert.equal(page.status, 200)
    assert.equal(await page.text(), 'site')
  }
})
