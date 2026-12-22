import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { resolve } from 'node:path'
import { after, before, test } from 'node:test'
import type { Browser, Page } from 'puppeteer-core'
import { launch, measure } from './chrome.ts'

let browser: Browser
let page: Page

before(async () => {
  browser = await launch()
  page = await browser.newPage()
})
after(async () => { await browser?.close() })

test('keeps wrapped lines, preformatted text, and shadow slots editable in paint order', async () => {
  await page.setContent(`<style>body{margin:0}p{font:16px/24px monospace;width:6ch;margin:0}</style>
    <main id="card" style="background:radial-gradient(white,black)">
      <p>one two three</p><pre>first\n  second</pre>
      <div id="host"><span>Slotted</span></div>
      <div dir="rtl">مرحبا</div>
      <details><summary>More</summary><div>Closed</div></details>
    </main>`)
  await page.evaluate(() => {
    document.querySelector('#host')!.attachShadow({ mode: 'open' }).innerHTML = '<section>Shadow<slot></slot></section>'
  })
  const { layers } = await measure(page)
  const text = layers.filter(l => l.text)
  assert.deepEqual(text.map(l => l.text), ['one', 'two', 'three', 'first', '  second', 'Shadow', 'Slotted', 'مرحبا', 'More'])
  assert.equal(text[1].y - text[0].y, 24)
  assert.equal(text[7].styles.direction, 'rtl')
  assert.equal(layers[text[6].parent!].name, 'section')
  assert.match(layers[text[0].parent!].styles['background-image'], /^radial-gradient/)
  assert.ok(layers.every((l, i) => !l.raster && (l.parent === null || l.parent < i)))
})

test('clips media, ignores hidden text and field values, and respects viewport versus full page', async () => {
  await page.setContent(`<style>body{margin:0}footer{margin-top:1500px}</style>
    <div style="width:30px;height:20px;overflow:hidden"><canvas width="120" height="90"></canvas></div>
    <div style="height:0;overflow:hidden">private clip</div>
    <input value="private input" style="background-image:url(data:,secret)">
    <textarea>private area</textarea><div contenteditable>private draft</div>
    <div hidden>private hidden</div><div style="opacity:0">private transparent</div>
    <input placeholder="Hint"><input type="submit" value="Search"><footer>End</footer>`)
  const capture = await measure(page)
  const images = capture.layers.filter(l => l.raster)
  assert.deepEqual(images.map(l => [l.x, l.y, l.width, l.height]), [[0, 0, 30, 20]])
  assert.doesNotMatch(JSON.stringify(capture), /private|secret/)
  assert.deepEqual(capture.layers.flatMap(l => l.text ?? []), ['Hint', 'Search'])
  assert.ok((await measure(page, true)).layers.some(l => l.text === 'End'))
  await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight))
  const scrolled = await measure(page)
  assert.ok(scrolled.scrollY > 0)
  assert.deepEqual(scrolled.layers.flatMap(l => l.text ?? []), ['End'])
})

test('rejects oversized captures instead of silently truncating layers', async () => {
  await page.setContent('<main style="height:17000px">Tall</main>')
  await assert.rejects(measure(page, true), /too large/)
  await page.setContent('<i style="position:absolute;background:red;width:1px;height:1px"></i>'.repeat(6001))
  await assert.rejects(measure(page), /6,000 layers/)
})

test('preserves image-replacement sprites and positions fixed overlays above later siblings', async () => {
  await page.setContent(`<main>
    <div id="wordmark" style="width:100px;height:20px;overflow:hidden;text-indent:-9999px;background:url(data:,sprite)">Hidden label</div>
    <div id="notice" style="position:fixed;top:12px">Editable notice</div>
  </main><footer>Footer</footer>`)
  const { layers } = await measure(page)
  assert.ok(layers.find(l => l.name === 'wordmark')?.raster)
  assert.doesNotMatch(JSON.stringify(layers), /Hidden label|data:,sprite/)
  const notice = layers.find(l => l.name === 'notice')!
  assert.equal(notice.parent, layers.find(l => l.name === 'footer')!.parent)
  assert.equal(notice.styles['z-index'], '1')
  assert.equal(layers.find(l => l.text === 'Editable notice')?.parent, layers.indexOf(notice))
})

test('masks editable text over media without erasing generated icon glyphs', async () => {
  await page.setContent(`<style>
    body { margin: 0; font: 24px/40px sans-serif }
    canvas { position: absolute; z-index: -1; background: white }
    main { text-shadow: 1px 1px black }
    i, b { position: absolute; top: 0; width: 40px; text-align: center; font-style: normal }
    #before { left: 160px } #after { left: 200px } b { left: 240px }
    #before::before, #after::after { content: '★' }
  </style><canvas width="150" height="40"></canvas><main>Editable<i id="before"></i></main><i id="after"></i><b>OK</b>`)
  const original = await page.content()
  const { layers } = await measure(page, false, true)
  assert.deepEqual(layers.filter(l => l.raster).map(l => l.name), ['canvas', 'before', 'after'])
  assert.deepEqual(layers.flatMap(l => l.text ?? []), ['Editable', 'OK'])
  const png = await page.screenshot({ encoding: 'base64', clip: { x: 0, y: 0, width: 280, height: 40 } })
  const ink = await page.evaluate(async data => {
    window.restoreSheetText?.()
    const image = new Image()
    image.src = `data:image/png;base64,${data}`
    await image.decode()
    const ctx = document.createElement('canvas').getContext('2d')!
    ctx.drawImage(image, 0, 0, 280, 40)
    return [[0, 150], [160, 40], [200, 40], [240, 40]].map(([x, w]) => ctx.getImageData(x, 0, w, 40).data.some(c => c < 128))
  }, png)
  assert.deepEqual(ink, [false, true, true, true])
  assert.equal(await page.content(), original)
  assert.equal(await page.evaluate(() => CSS.highlights.size), 0)
})

test('loads dist as an extension, retries a failed save and posts only needed pixels', async t => {
  const origin = 'chrome-extension://ajploeopenkcmndaloiimakhbmdcbceg'
  const posts: { origin?: string, body: Snapshot }[] = []
  const server = createServer(async (req, res) => {
    if (req.url === '/ready') return res.end('{"ready":true}')
    if (req.url !== '/api/capture') return res.end('<title>Fixture</title><main>Editable</main>')
    const chunks = []
    for await (const chunk of req) chunks.push(chunk)
    const body: Snapshot = JSON.parse(Buffer.concat(chunks).toString())
    posts.push({ origin: req.headers.origin, body })
    if (posts.length === 1) return res.writeHead(400).end('{"error":"Test rejection"}')
    res.end(JSON.stringify({
      layers: body.layers.length,
      textRuns: body.layers.filter(l => l.text).length,
      images: body.layers.filter(l => l.raster).length,
    }))
  })
  server.listen(4100, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => { server.close() })
  const extension = await browser.installExtension(resolve('dist'))
  assert.equal(`chrome-extension://${extension.id}`, origin)
  await page.goto('http://localhost:4100/')
  await page.bringToFront()
  await page.triggerExtensionAction(extension)
  const target = await browser.waitForTarget(t => t.url() === `${origin}/popup.html`)
  const popup = await target.asPage()
  await popup.waitForSelector('button:enabled')
  await popup.click('button')
  await popup.waitForSelector('[data-state="error"]')
  assert.match(await popup.evaluate(() => document.body.innerText), /Test rejection/)
  assert.equal(posts[0].origin, origin)
  assert.equal(posts[0].body.png, undefined)
  assert.ok(posts[0].body.layers.some(l => l.text === 'Editable'))
  await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.style.cssText = 'position:absolute;top:0;left:0;z-index:-1;background:white'
    document.body.append(canvas)
  })
  await popup.click('button')
  await popup.waitForSelector('[data-state="saved"]')
  assert.match(await popup.evaluate(() => document.body.innerText), /1 text run, 1 image\./)
  assert.equal(posts.length, 2)
  assert.match(posts[1].body.png ?? '', /^iVBORw0KGgo/)
  const clean = await popup.evaluate(async png => {
    const image = new Image()
    image.src = `data:image/png;base64,${png}`
    await image.decode()
    const ctx = document.createElement('canvas').getContext('2d')!
    ctx.drawImage(image, 0, 0)
    return ctx.getImageData(0, 0, 100, 50).data.every(channel => channel === 255)
  }, posts[1].body.png)
  assert.ok(clean, 'the background crop must not contain another copy of the editable text')
  assert.equal(await page.evaluate(() => document.adoptedStyleSheets.length), 0)
})
