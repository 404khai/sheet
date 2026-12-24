import assert from 'node:assert/strict'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { resolve } from 'node:path'
import { after, before, test, type TestContext } from 'node:test'
import type { Browser, Extension, Page } from 'puppeteer-core'
import { launch, measure } from './chrome.ts'

interface Post { url: string; origin?: string | undefined; body: Snapshot }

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
  assert.deepEqual(layers.filter(l => l.raster).map(l => l.name), ['summary'], 'only the disclosure triangle is a picture')
  assert.ok(layers.every((l, i) => (l.parent === null || l.parent < i)))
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
  assert.ok(layers.indexOf(notice) > layers.findIndex(l => l.text === 'Footer'))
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

test('leaves out tooltips and labels hidden by clipping', async () => {
  await page.setContent(`<style>body{margin:0} span{position:absolute;padding:4px;background:black;color:white}</style>
    <button>Copy</button>
    <span style="clip-path:inset(50%)">hidden tooltip</span>
    <span style="clip-path:inset(0 100% 0 0 round 4px)">hidden reveal</span>
    <span style="clip-path:circle(0px at 50% 50%)">hidden circle</span>
    <span style="clip:rect(0 0 0 0)">hidden label</span>
    <span style="clip-path:inset(-20px)">Shown</span>
    <canvas id="half" style="position:absolute;left:0;top:100px;width:100px;height:40px;clip-path:inset(0 50% 25% 10px)"></canvas>`)
  const { layers } = await measure(page)
  assert.deepEqual(layers.flatMap(l => l.text ?? []), ['Copy', 'Shown'])
  const half = layers.find(l => l.name === 'half')!
  assert.deepEqual([half.x, half.y, half.width, half.height], [10, 100, 40, 30])
})

test('measures clips through transforms, reference boxes and fixed descendants', async () => {
  await page.setContent(`<style>body{margin:0} canvas{position:absolute;left:0;top:0;width:100px;height:100px}</style>
    <canvas id="scaled" style="transform:scale(.5);transform-origin:0 0;clip-path:inset(40px)"></canvas>
    <div style="scale:.5;transform-origin:0 0;position:absolute;width:100px;height:100px">
      <canvas id="legacy" style="clip:rect(10px 90px auto 20px)"></canvas></div>
    <canvas id="margin" style="margin:50px;clip-path:inset(60px) margin-box"></canvas>
    <canvas id="turned" style="transform:rotate(90deg);clip-path:inset(0 60px 0 0)"></canvas>
    <canvas id="gone" style="transform:rotate(45deg);clip-path:inset(50%)"></canvas>
    <div style="position:absolute;left:0;top:0;width:200px;height:200px;clip-path:inset(0 0 0 50%)">
      <canvas id="fixed" style="position:fixed;width:200px"></canvas></div>`)
  const { layers } = await measure(page)
  const boxes = Object.fromEntries(layers.filter(l => l.raster).map(l => [l.name, [l.x, l.y, l.width, l.height].map(Math.round)]))
  assert.deepEqual(boxes, {
    scaled: [20, 20, 10, 10],
    legacy: [10, 5, 35, 45],
    margin: [50, 50, 100, 100],
    turned: [0, 0, 100, 100],
    fixed: [100, 0, 100, 100],
  })
})

test('redraws fixed backgrounds where they showed, without waiting on each slow image', async t => {
  // Images that never answer.
  const server = createServer((req, res) => {
    if (req.url === '/') res.end('<!doctype html>')
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => { server.close(); server.closeAllConnections() })
  const tab = await browser.newPage()
  await tab.setViewport({ width: 640, height: 480 })
  await tab.goto(`http://127.0.0.1:${(server.address() as { port: number }).port}/`, { waitUntil: 'domcontentloaded' })
  const svg = 'data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22100%22 height=%22100%22/%3E'
  await tab.evaluate(svg => {
    const box = (id: string, css: string, image = svg) => {
      const el = document.body.appendChild(document.createElement('div'))
      el.id = id
      el.style.cssText = `height:100px;background:url("${image}") center/cover fixed;${css}`
    }
    document.body.style.margin = '0'
    box('sized', 'background-size:50px')
    box('tall', 'height:1000px;padding:20px;border:5px solid;background-origin:content-box')
    box('below', 'background-size:50px')
    for (let i = 0; i < 20; i++) box(`slow${i}`, '', `/slow${i}.png`)
  }, svg)
  const script = readFileSync('dist/capture.js', 'utf8')
  const result = await tab.evaluate(`${script}
    (async () => {
      const start = performance.now()
      await placeFixedBackgrounds()
      const of = id => { const s = getComputedStyle(document.getElementById(id)); return [s.backgroundAttachment, s.backgroundOrigin, s.backgroundPosition] }
      return { seconds: (performance.now() - start) / 1000, tall: of('tall'), sized: of('sized')[0], below: of('below')[0] }
    })()`) as { seconds: number, tall: string[], sized: string, below: string }
  const hidden = await tab.evaluate(`${script}
    (async () => {
      document.body.innerHTML = '<div style="opacity:0"><div style="height:100px;background:url(/hidden.png) center/cover fixed"></div></div>'
      const start = performance.now()
      await placeFixedBackgrounds()
      return (performance.now() - start) / 1000
    })()`) as number
  await tab.close()
  assert.ok(hidden < 1, `waited ${hidden}s for a hidden image`)
  assert.ok(result.seconds < 4, `waited ${result.seconds}s`)
  // A 640 pixel cover of the screen, centred on it, measured from the padding box's corner at (5, 105).
  assert.deepEqual(result.tall, ['scroll', 'padding-box', '-5px -185px'])
  assert.equal(result.sized, 'fixed')
  assert.equal(result.below, 'scroll')
})

test('hangs lifted boxes above what they cover and keeps the document order elsewhere', async () => {
  await page.setContent(`<style>body{margin:0} div{width:100px;height:20px} [id]{background:red}</style>
    <section><div id="menu" style="position:absolute;top:10px;height:60px;z-index:2">Menu</div><div id="first"></div></section>
    <section><div id="second" style="position:relative"></div><div id="third"></div></section>
    <section style="overflow:hidden;height:20px"><div id="escapes" style="position:absolute;left:200px;top:50px;height:90px"></div>
      <div id="clipped" style="position:relative;height:90px"></div></section>
    <section><div id="behind" style="position:relative;top:-20px;z-index:-1"></div></section>`)
  const { layers } = await measure(page)
  const at = (name: string) => layers.findIndex(l => l.name === name)
  assert.ok(at('menu') > at('third'), 'the menu covers the next section')
  assert.ok(at('first') < at('second') && at('second') < at('third'))
  assert.ok(at('behind') >= 0 && at('escapes') >= 0)
  assert.ok(at('behind') < at('clipped'), 'a negative z-index goes underneath')
  const clips = (i: number): boolean => i >= 0 && (/overflow/.test(Object.keys(layers[i].styles).join()) || clips(layers[i].parent ?? -1))
  assert.ok(clips(at('clipped')))
  assert.ok(!clips(at('escapes')), 'overflow does not clip what is positioned against the page')
})

test('rebuilds gradient text, turned boxes, generated boxes, markers, controls and ellipses', async () => {
  await page.setContent(`<style>
      body { margin: 0; font: 20px/30px Arial }
      h1 { margin: 0; background: linear-gradient(90deg, red, blue); background-clip: text; color: transparent }
      #tag { width: 100px; background: gold; transform: rotate(-6deg) }
      #tab { position: relative } #tab::after { content: ''; position: absolute; left: 0; bottom: 0; width: 40px; height: 3px; background: red }
      #star::before { content: '★ ' } #tab::before { content: ''; display: table }
      #cut { width: 100px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis }
      #pill { border-radius: calc(infinity * 1px); background: lab(50 40 20) }
      #group { opacity: .5 }
    </style><h1>Gradient</h1><div id="tag">Turned</div><div id="tab">Tab</div><div id="star">Star</div>
    <ul><li>Item</li></ul><input type="checkbox" checked><div id="cut">A label that does not fit</div><div id="pill">Pill</div>
    <a href="#"><span>Linked</span></a><div id="group"><canvas width="10" height="10"></canvas><b>Faded</b></div>`)
  const { layers } = await measure(page)
  const text = (value: string) => layers.find(l => l.text === value)!
  assert.equal(text('Gradient').styles['background-clip'], 'text')
  assert.match(text('Gradient').styles['background-image'], /^linear-gradient/)
  const tag = layers.find(l => l.name === 'tag')!
  assert.match(tag.styles.transform, /^matrix\(0\.9945/)
  assert.deepEqual([tag.width, tag.height, tag.styles['transform-origin']], [100, 30, '50% 50%'])
  const tab = layers.find(l => l.name === '::after')!, holder = layers.find(l => l.name === 'tab')
  assert.deepEqual([tab.x, tab.width, tab.height, tab.raster], [0, 40, 3, false])
  assert.equal(holder, undefined)
  assert.deepEqual(layers.filter(l => l.raster).map(l => l.name), ['star', 'Marker', 'input', 'canvas'])
  assert.ok(layers.some(l => l.text && /^A la.*…$/.test(l.text) && l.width <= 100))
  const pill = layers.find(l => l.name === 'pill')!
  assert.equal(pill.styles['border-top-left-radius'], '9999px')
  assert.match(pill.styles['background-color'], /^rgba\(\d+, \d+, \d+, 1\)$/)
  assert.equal(text('Linked').styles['text-decoration-line'], 'underline')
  assert.equal(layers.find(l => l.name === 'group')?.styles.opacity, undefined, 'the picture already shows the opacity')
  assert.equal(text('Faded').styles.opacity, '0.5')
  assert.ok(text('Star').baseline! > 10)
  assert.equal(await page.evaluate(() => document.querySelector('#tag')!.getAttribute('style')), null)
})

test('keeps outlined text, generated scales, uneven rings, rounded clips and faded paint', async () => {
  await page.setContent(`<style>body{margin:0;font:20px/30px Arial}</style>
    <div id="hollow" style="-webkit-text-fill-color:transparent;-webkit-text-stroke:1px black">Outlined</div>
    <div style="-webkit-text-fill-color:transparent">Invisible</div>
    <style>#dot{position:relative;height:80px} #dot::before{content:'';position:absolute;left:0;top:0;width:10px;height:10px;background:red;scale:2;transform:scale(3);transform-origin:0 0}</style>
    <div id="dot"></div>
    <div id="ring" style="width:100px;height:100px;padding:1px 10px 10px 1px;background:linear-gradient(red,blue);
      mask:linear-gradient(#000 0 0) content-box exclude,linear-gradient(#000 0 0)"></div>
    <div id="round" style="width:100px;height:100px;overflow:hidden;border-radius:50px"><div id="lift" style="position:relative;z-index:1;height:100px;background:red"></div></div>
    <div id="over" style="margin-top:-50px;height:60px;background:blue"></div>
    <div id="half" style="opacity:.5;background:red;border-radius:4px"><canvas width="10" height="10"></canvas></div>
    <div id="wide" style="width:200px;transform:rotate(20deg)">X</div>
    <div id="holder" style="width:200px;height:50px;margin-left:300px;transform:rotate(20deg)"><i id="corner" style="position:absolute;left:0;top:0;width:9px;height:9px;background:red"></i></div>`)
  const { layers } = await measure(page)
  const find = (name: string) => layers.find(l => l.name === name)!
  assert.ok(find('Outlined').styles['-webkit-text-stroke-width'])
  assert.ok(!layers.some(l => l.text === 'Invisible'))
  assert.deepEqual([find('::before').width, find('::before').height], [60, 60])
  const ring = layers.filter(l => l.name === 'ring')
  assert.ok(ring.length === 4 && ring.every(l => Math.min(l.width, l.height) >= 10))
  const lift = find('lift')
  assert.ok(layers.indexOf(lift) > layers.indexOf(find('over')), 'it covers what follows')
  assert.equal(layers[lift.parent!].styles['border-top-left-radius'], '50px')
  const half = layers.filter(l => l.name === 'half')
  assert.deepEqual(half.map(l => [l.styles['background-color'], l.styles.opacity]), [[undefined, undefined], ['rgb(255, 0, 0)', '0.5']])
  assert.ok(layers.indexOf(half[1]) < layers.findIndex(l => l.name === 'canvas'))
  assert.equal(find('wide').width, 200)
  assert.match(find('wide').styles.transform, /^matrix/)
  const holder = find('holder'), corner = find('corner')
  assert.deepEqual([corner.x, corner.y], [holder.x, holder.y])
})

test('never photographs typed text that a background is cut to', async () => {
  const cut = 'background:linear-gradient(black,black);background-clip:text;color:transparent'
  await page.setContent(`<style>body{margin:0;background:white} * {font:20px/40px Arial} body>div{position:absolute;left:0;width:300px;height:40px}</style>
    <div style="top:0;transform:rotateY(10deg)"><p contenteditable style="margin:0;${cut}">private</p></div>
    <div style="top:60px;transform:rotateY(10deg)"><div contenteditable><b style="${cut}">private</b></div></div>
    <div style="top:120px;transform:rotateY(10deg);${cut}"><span contenteditable>private</span></div>
    <div style="top:180px;transform:rotateY(10deg)"><input value="private" style="border:0;${cut}"></div>
    <div style="top:240px;background:url(data:,x) black;background-clip:text;color:transparent" contenteditable>private</div>
    <div style="top:300px;transform:rotateY(10deg);${cut}">Public</div>`)
  const before = await page.content()
  const ink = async () => {
    const png = await page.screenshot({ encoding: 'base64', clip: { x: 0, y: 0, width: 300, height: 360 } })
    return page.evaluate(async data => {
      const image = new Image()
      image.src = `data:image/png;base64,${data}`
      await image.decode()
      const ctx = Object.assign(document.createElement('canvas'), { width: 300, height: 360 }).getContext('2d')!
      ctx.drawImage(image, 0, 0, 300, 360)
      return [0, 60, 120, 180, 240, 300].map(y => ctx.getImageData(0, y, 300, 40).data.some(c => c < 100))
    }, png)
  }
  assert.deepEqual(await ink(), Array(6).fill(true))
  const { layers } = await measure(page, false, true)
  assert.doesNotMatch(JSON.stringify(layers), /private/)
  assert.deepEqual(await ink(), [false, false, false, false, false, true])
  await page.evaluate(() => window.restoreSheetText?.())
  assert.equal(await page.content(), before)
})

test('never photographs what was typed or chosen', async () => {
  await page.setContent(`<style>body{margin:0;background:white} * {font:20px Arial} canvas{position:absolute;left:0;width:600px;height:50px;background:white}
      input,textarea,p{position:absolute;left:0;box-sizing:border-box;width:300px;height:40px;margin:0;border:0;background:white;color:black;outline:0}</style>
    <div style="transform:rotateY(10deg);position:absolute;top:0;width:400px;height:50px"><input value="private"></div>
    <div style="transform:rotate(1deg);position:absolute;top:60px;width:400px;height:50px"><canvas></canvas><input value="private"></div>
    <div id="host" style="position:absolute;top:120px"></div>
    <div style="position:absolute;top:180px"><canvas></canvas><p contenteditable style="text-shadow:0 0 black"><b>private</b></p></div>
    <div style="position:absolute;top:240px"><canvas></canvas><textarea>private</textarea></div>
    <div style="position:absolute;top:300px"><input type="file"></div>
    <div style="position:absolute;top:360px"><canvas></canvas><div style="position:absolute;width:400px;height:50px;background:white"><input value="private"></div></div>`)
  await page.evaluate(() => {
    document.querySelector('#host')!.attachShadow({ mode: 'open' }).innerHTML =
      '<canvas style="position:absolute;width:600px;height:50px;background:white"></canvas><input value="private" style="position:absolute;border:0;color:black;background:white;height:40px">'
    const files = new DataTransfer()
    files.items.add(new File([''], 'private-name.txt'))
    document.querySelector<HTMLInputElement>('[type=file]')!.files = files.files
  })
  const before = await page.content()
  const ink = async () => {
    const png = await page.screenshot({ encoding: 'base64', clip: { x: 0, y: 0, width: 600, height: 420 } })
    return page.evaluate(async data => {
      const image = new Image()
      image.src = `data:image/png;base64,${data}`
      await image.decode()
      const ctx = Object.assign(document.createElement('canvas'), { width: 600, height: 420 }).getContext('2d')!
      ctx.drawImage(image, 0, 0, 600, 420)
      // The file button's own label stays, so look only at the name beside it.
      return [0, 60, 120, 180, 240, 300, 360].map(y => ctx.getImageData(y === 300 ? 130 : 0, y, 170, 40).data.some(c => c < 100))
    }, png)
  }
  assert.deepEqual(await ink(), Array(7).fill(true))
  const { layers } = await measure(page, false, true)
  assert.doesNotMatch(JSON.stringify(layers), /private/)
  assert.deepEqual(await ink(), Array(7).fill(false))
  await page.evaluate(() => window.restoreSheetText?.())
  assert.equal(await page.content(), before)
})

// The panel lives in a closed shadow root, so read it from the extension's own world.
async function openPanel(tab: Page, extension: Extension) {
  await tab.bringToFront()
  await tab.triggerExtensionAction(extension)
  await tab.waitForSelector('sheet-capture[data-state=pick]', { timeout: 5000 })
}
const settled = (tab: Page) => tab.waitForSelector('sheet-capture[data-state=done], sheet-capture[data-state=error]', { timeout: 20000 })
async function message(tab: Page) {
  await settled(tab)
  return words(tab)
}
async function words(tab: Page) {
  const { nodes } = await tab.createCDPSession().then(session => session.send('Accessibility.getFullAXTree'))
  return nodes.map(node => String(node.name?.value ?? '')).join('\n')
}
// Buttons sit at the end of a bar in the middle of the screen's lower edge.
async function press(tab: Page, name: string) {
  const session = await tab.createCDPSession()
  const { nodes } = await session.send('Accessibility.getFullAXTree')
  const node = nodes.find(node => node.role?.value === 'button' && node.name?.value === name)
  assert.ok(node, `no ${name} button`)
  const { model } = await session.send('DOM.getBoxModel', { backendNodeId: node.backendDOMNodeId! })
  const [x1, y1, , , x2, y2] = model.border
  await tab.mouse.click((x1! + x2!) / 2, (y1! + y2!) / 2)
}
async function receiver(t: TestContext, html: string, reply: (posts: Post[]) => [number, object] | Promise<[number, object]> = () => [200, { layers: 1 }]) {
  const posts: Post[] = []
  const server = createServer(async (req, res) => {
    if (req.url === '/ready') return res.end('{"ready":true}')
    if (!req.url!.startsWith('/api/capture')) return res.writeHead(200, { 'Content-Type': 'text/html' }).end(html)
    const chunks = []
    for await (const chunk of req) chunks.push(chunk)
    posts.push({ url: req.url!, origin: req.headers.origin, body: JSON.parse(Buffer.concat(chunks).toString()) })
    const [status, body] = await reply(posts)
    res.writeHead(status).end(JSON.stringify(body))
  })
  server.listen(4100, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => { server.close(); server.closeAllConnections() })
  const extension = await browser.installExtension(resolve('dist'))
  // Chrome drops a press of its toolbar button until the worker listens for one.
  const worker = (await (await browser.waitForTarget(target => target.type() === 'service_worker')).worker())!
  const listening = await worker.evaluate(async () => {
    for (let i = 0; i < 1000 && !chrome.action.onClicked.hasListeners(); i++) await new Promise(done => setTimeout(done, 10))
    // Chrome answers in order, so by now it knows about the listener too.
    await chrome.action.getBadgeText({})
    return chrome.action.onClicked.hasListeners()
  })
  assert.ok(listening, 'the extension worker started')
  const tab = await browser.newPage()
  t.after(() => tab.close())
  await tab.goto('http://localhost:4100/')
  return { posts, extension, worker, tab }
}

test('saves the viewport, retries a failed save and posts only needed pixels', async t => {
  const { posts, extension, tab } = await receiver(t, '<title>Fixture</title><main>Editable</main>',
    posts => posts.length === 1 ? [400, { error: 'Test rejection' }] : [200, { layers: 2 }])
  const origin = 'chrome-extension://ajploeopenkcmndaloiimakhbmdcbceg'
  assert.equal(`chrome-extension://${extension.id}`, origin)
  await openPanel(tab, extension)
  await press(tab, 'Viewport')
  assert.match(await message(tab), /Test rejection/)
  assert.deepEqual([posts[0].origin, posts[0].url, posts[0].body.png], [origin, '/api/capture', undefined])
  assert.deepEqual(posts[0].body.layers.flatMap(l => l.text ?? []), ['Editable'], 'the panel itself is not saved')
  await tab.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.style.cssText = 'position:absolute;top:0;left:0;z-index:-1;background:white'
    document.body.append(canvas)
  })
  await press(tab, 'Try again')
  assert.match(await message(tab), /Saved as a new design in Sheet/)
  assert.match(posts[1].body.png ?? '', /^iVBORw0KGgo/)
  const marks = await tab.evaluate(async png => {
    const image = new Image()
    image.src = `data:image/png;base64,${png}`
    await image.decode()
    const ctx = document.createElement('canvas').getContext('2d')!
    ctx.drawImage(image, 0, 0)
    const { data } = ctx.getImageData(0, 0, 100, 50)
    // Smoothed letters tint the pixel beside them, which hiding the text leaves behind.
    return Array.from({ length: 5000 }, (_, i) => [i % 100, Math.floor(i / 100), ...data.slice(i * 4, i * 4 + 4)])
      .filter(([, , ...channels]) => channels.some(channel => channel < 230)).slice(0, 5)
  }, posts[1].body.png)
  assert.deepEqual(marks, [], 'the background crop must not contain another copy of the editable text')
  assert.equal(await tab.evaluate(() => document.adoptedStyleSheets.length), 0)
})

test('saves the part that was picked, with the page around it left alone', async t => {
  const { posts, extension, tab } = await receiver(t, `<!doctype html><style>
      body { margin: 0; background: rgb(10, 20, 30); color: white } section { height: 120px }
      #card { position: absolute; left: 50px; top: 200px; width: 300px; height: 100px }
      canvas { position: absolute; left: 10px; top: 20px; width: 40px; height: 40px; background: rgb(0, 128, 0) }
      #far { position: absolute; top: 1500px; left: 20px; width: 200px; height: 1400px; background: rgb(0, 0, 255) }
      #far canvas { top: 1300px; background: rgb(255, 0, 0) }
    </style><section>Before</section><button id="card" onclick="document.title = 'clicked'"><canvas></canvas><b>Card</b></button><div id="far"><canvas></canvas></div>`,
  () => [200, { layers: 1, addedTo: 'Moodboard' }])
  await openPanel(tab, extension)
  await tab.mouse.move(200, 250)
  await tab.mouse.click(70, 230)
  assert.match(await message(tab), /Added to Moodboard/)
  assert.equal(posts[0].url, '/api/capture?into=open')
  assert.deepEqual([posts[0].body.width, posts[0].body.height, posts[0].body.layers.at(-1)!.name], [40, 40, 'canvas'])
  assert.equal(await tab.title(), '', 'the page never sees the click')

  await tab.keyboard.press('Escape')
  await openPanel(tab, extension)
  await tab.mouse.move(70, 230)
  await tab.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))))
  await tab.keyboard.press('ArrowUp')
  await tab.keyboard.press('Enter')
  await message(tab)
  const card = posts[1].body
  assert.deepEqual([card.width, card.height], [300, 100])
  assert.deepEqual(card.layers.flatMap(l => l.text ?? []), ['Card'])
  assert.equal(card.layers[0].styles['background-color'], 'rgb(10, 20, 30)', 'the page behind it comes along')
  const image = card.layers.find(l => l.raster)!
  const colour = (png: string, x: number, y: number) => tab.evaluate(async (png, x, y) => {
    const image = new Image()
    image.src = `data:image/png;base64,${png}`
    await image.decode()
    const ctx = Object.assign(document.createElement('canvas'), { width: image.width, height: image.height }).getContext('2d')!
    ctx.drawImage(image, 0, 0)
    return [...ctx.getImageData(x * image.width, y * image.height, 1, 1).data]
  }, png, x, y)
  assert.deepEqual(await colour(card.png!, (image.x + 20) / 300, (image.y + 20) / 100), [0, 128, 0, 255])

  // Taller than the screen and below the fold.
  await tab.keyboard.press('Escape')
  await tab.evaluate(() => window.scrollTo(0, 1500))
  await openPanel(tab, extension)
  await tab.mouse.click(100, 200)
  await message(tab)
  const far = posts[2].body
  assert.deepEqual([far.width, far.height, far.left, far.top], [200, 1400, 20, 1500])
  assert.deepEqual(await colour(far.png!, 30 / 200, 1320 / 1400), [255, 0, 0, 255])
  assert.equal(await tab.evaluate(() => scrollY), 1500)
})

test('leaves nothing behind when it is closed', async t => {
  const { posts, extension, tab } = await receiver(t, '<!doctype html><body style="height:9000px"><input autofocus><canvas></canvas>')
  await tab.waitForFunction(() => document.activeElement?.localName === 'input')
  const original = await tab.evaluate(() => document.documentElement.outerHTML)
  await openPanel(tab, extension)
  await tab.keyboard.press('Escape')
  await tab.waitForSelector('sheet-capture', { hidden: true })
  assert.equal(await tab.evaluate(() => document.activeElement?.localName), 'input')
  await openPanel(tab, extension)
  await tab.triggerExtensionAction(extension)
  await tab.waitForSelector('sheet-capture', { hidden: true })
  await openPanel(tab, extension)
  await press(tab, 'Full page')
  await tab.waitForSelector('sheet-capture[data-state=busy]')
  await tab.waitForFunction(() => scrollY > 0)
  await tab.keyboard.press('Escape')
  await new Promise(done => setTimeout(done, 400))
  assert.equal(await tab.evaluate(() => scrollY), 0, 'closing it stops the scrolling at once')
  await new Promise(done => setTimeout(done, 3000))
  assert.equal(posts.length, 0, 'closing it stops the save')
  assert.equal(await tab.evaluate(() => document.documentElement.outerHTML), original)
  assert.equal(await tab.evaluate(() => document.adoptedStyleSheets.length), 0)
})

test('says how a save ended when it was closed too late to stop it', async t => {
  let finish = () => {}
  const held = new Promise<void>(done => { finish = done })
  const { posts, extension, tab } = await receiver(t, '<main>Editable</main>', async () => {
    await held
    return [200, { layers: 1, addedTo: 'Moodboard' }]
  })
  t.after(finish)
  await openPanel(tab, extension)
  await press(tab, 'Viewport')
  for (let i = 0; !posts.length && i < 100; i++) await new Promise(done => setTimeout(done, 50))
  assert.equal(posts.length, 1)
  await tab.keyboard.press('Escape')
  await tab.waitForSelector('sheet-capture', { hidden: true })
  finish()
  await new Promise(done => setTimeout(done, 500))
  await openPanel(tab, extension)
  assert.match(await words(tab), /Last save: Added to Moodboard/)
  await tab.keyboard.press('Escape')
  await openPanel(tab, extension)
  assert.doesNotMatch(await words(tab), /Last save/, 'it is said once')
})

test('opens when the tab hears of its access after the click', async t => {
  const { extension, worker, tab } = await receiver(t, '<main>Editable</main>')
  // Chrome does this now and then on a busy computer. Refuse the first try the same way.
  await worker.evaluate(() => {
    const { executeScript } = chrome.scripting
    chrome.scripting.executeScript = async () => {
      chrome.scripting.executeScript = executeScript
      throw Error('Cannot access contents of the page. Extension manifest must request permission to access the respective host.')
    }
  })
  await openPanel(tab, extension)
})

test('gives focus back once, then leaves it alone', async t => {
  const { extension, tab } = await receiver(t, '<!doctype html><input id="first" autofocus><input id="second">')
  const active = () => tab.evaluate(() => document.activeElement?.id)
  await tab.waitForFunction(() => document.activeElement?.id === 'first')
  await openPanel(tab, extension)
  await press(tab, 'Viewport')
  await message(tab)
  assert.equal(await active(), 'first')
  await tab.focus('#second')
  await tab.waitForSelector('sheet-capture', { hidden: true })
  assert.equal(await active(), 'second')
})

test('explains how to recover when Sheet does not recognize the extension', async t => {
  const { extension, tab } = await receiver(t, '<title>Fixture</title><main>Editable</main>', () => [403, { error: 'Use the Sheet Chrome extension.' }])
  await openPanel(tab, extension)
  await press(tab, 'Viewport')
  const text = await message(tab)
  assert.ok(text.includes(extension.id))
  assert.match(text, /Update Sheet first\. If captures are still refused, reinstall/)
})

test('captures the whole page from any scroll position, or only the viewport', async t => {
  const html = `<!doctype html><title>Long</title><style>
      body { margin: 0; height: 3000px; position: relative }
      canvas { position: absolute; left: 0; width: 200px; height: 100px }
      header { position: fixed; inset: 0 0 auto; height: 60px; background: red }
      aside { position: sticky; top: 0; width: 100px; height: 40px }
    </style><header>Header</header><aside>Sticky</aside>
    <canvas id="top" style="top:100px;background:rgb(0,0,255)"></canvas>
    <div id="lazy" style="position:absolute;top:1800px"></div>
    <canvas id="end" style="top:2900px;background:rgb(0,128,0)"></canvas>
    <canvas id="moving" style="top:400px;height:600px"></canvas>
    <canvas id="tall" style="top:1100px;left:400px;height:1500px;background:rgb(255,0,255)"></canvas>
    <p style="position:absolute;top:2700px">Last words</p>
    <script>new IntersectionObserver(([e], o) => {
      if (e.isIntersecting) { lazy.textContent = 'Lazy section'; o.disconnect() }
    }).observe(lazy)
    setInterval(() => { moving.style.background = 'rgb(' + (Date.now() / 100 % 256 | 0) + ',9,9)' }, 100)</script>`
  const { posts: saved, extension, tab } = await receiver(t, html)
  const original = await tab.evaluate(() => document.querySelector('header')!.outerHTML)
  const run = async (area: 'Full page' | 'Viewport') => {
    await openPanel(tab, extension)
    if (area === 'Viewport') await press(tab, area)
    else {
      await tab.keyboard.down('Control')
      await tab.keyboard.press('Enter')
      await tab.keyboard.up('Control')
    }
    assert.match(await message(tab), /Saved as a new design in Sheet/)
    await tab.keyboard.press('Escape')
    return saved.at(-1)!.body
  }
  const text = (page: Snapshot) => page.layers.flatMap(l => l.text ?? [])

  await tab.evaluate(() => window.scrollTo(0, 700))
  const full = await run('Full page')
  assert.equal(full.height, 3000)
  assert.deepEqual(text(full).sort(), ['Header', 'Last words', 'Lazy section', 'Sticky'])
  assert.equal(full.layers.find(l => l.name === 'header')?.y, 0)
  assert.equal(full.layers.find(l => l.name === 'aside')?.y, 0)
  const colors = await tab.evaluate(async ({ png, width }) => {
    const image = new Image()
    image.src = `data:image/png;base64,${png}`
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = image.width
    canvas.height = image.height
    const ctx = canvas.getContext('2d')!
    ctx.drawImage(image, 0, 0)
    const scale = image.width / width
    const at = (x: number, y: number) => [...ctx.getImageData(x * scale, y * scale, 1, 1).data]
    return {
      ends: [105, 195, 2905, 2995].map(y => at(50, y)),
      moving: [405, 995].map(y => at(50, y)),
      tall: Array.from({ length: 1490 }, (_, i) => at(450, 1105 + i)).every(c => c.join() === '255,0,255,255'),
    }
  }, { png: full.png!, width: full.width })
  const blue = [0, 0, 255, 255], green = [0, 128, 0, 255]
  assert.deepEqual(colors.ends, [blue, blue, green, green])
  assert.equal(colors.moving[0][3], 255)
  assert.deepEqual(colors.moving[0], colors.moving[1], 'an image that fits on one screen comes from one screenshot')
  assert.ok(colors.tall, 'an image taller than the screen has no gaps')
  assert.equal(await tab.evaluate(() => scrollY), 700)
  assert.equal(await tab.evaluate(() => document.querySelector('header')!.outerHTML), original)
  assert.equal(await tab.evaluate(() => document.adoptedStyleSheets.length), 0)

  await tab.evaluate(() => {
    document.body.innerHTML = `<canvas style="position:absolute;top:${innerHeight - 100}px;width:200px;height:200px;background:rgb(0,0,255)"></canvas>
      <canvas id="contained" style="position:fixed;top:2000px;width:200px;height:200px;background:rgb(0,128,0)"></canvas>`
    document.body.style.transform = 'translateZ(0)'
  })
  const crossing = await run('Full page')
  const pixels = await tab.evaluate(async ({ png, width, layers }) => {
    const image = new Image()
    image.src = `data:image/png;base64,${png}`
    await image.decode()
    const ctx = Object.assign(document.createElement('canvas'), { width: image.width, height: image.height }).getContext('2d')!
    ctx.drawImage(image, 0, 0)
    const scale = image.width / width
    return layers.filter(l => l.raster).map(l => [...ctx.getImageData((l.x + 50) * scale, (l.y + 150) * scale, 1, 1).data])
  }, { png: crossing.png!, width: crossing.width, layers: crossing.layers })
  assert.deepEqual(pixels, [blue, green], 'an image across the fold, and a fixed one that scrolls with a transformed body')

  const viewport = await run('Viewport')
  assert.ok(viewport.height < 1000)
  assert.ok(!text(viewport).includes('Last words'))
})

test('holds a page that resizes on scroll still while its images are photographed', async () => {
  // Earlier tests leave other tabs in front, and a background tab paints no frames.
  await page.bringToFront()
  await page.setContent(`<style>body{margin:0}section{height:600px}</style>
    <section></section><div id="hero" style="height:350px"></div><section></section><section></section><section></section>
    <script>addEventListener('scroll', () => { hero.style.height = 350 - Math.max(0, scrollY - 300) / 4 + 'px' })</script>`)
  const script = readFileSync('dist/capture.js', 'utf8')
  const heights = await page.evaluate(`${script}
    (async () => {
      const height = () => document.documentElement.scrollHeight
      await preparePage(32000)
      const measured = height()
      await window.showSheetTile(900)
      const shown = [scrollY, height()]
      window.restoreSheetPage()
      window.scrollTo(0, 900)
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))
      return [measured, shown, height()]
    })()`)
  // Unchanged while captured; the page hears its own scrolling again afterwards.
  assert.deepEqual(heights, [2750, [900, 2750], 2600])
})

const resizes = `<style>body{margin:0}section{height:600px}</style>
  <section></section><div id="hero" style="height:350px"></div><section></section><section></section><section></section>
  <script>addEventListener('scroll', () => { hero.style.height = 350 - Math.max(0, scrollY - 300) / 4 + 'px' })</script>`

test('lets the page catch up when capture ends where the person already was', async () => {
  // A fresh tab: one left scrolled by an earlier test would not fire the scroll events.
  const tab = await browser.newPage()
  await tab.setContent(resizes)
  const script = readFileSync('dist/capture.js', 'utf8')
  const heights = await tab.evaluate(`${script}
    (async () => {
      const height = () => document.documentElement.scrollHeight
      const frames = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))
      window.scrollTo(0, 900)
      await frames()
      const before = height()
      await preparePage(32000)
      await window.showSheetTile(900)
      window.restoreSheetPage()
      await frames()
      return [before, height()]
    })()`)
  await tab.close()
  assert.deepEqual(heights, [2600, 2600])
})

test('leaves no scroll hold behind when restored while the page is still settling', async () => {
  // A fresh tab: one left scrolled by an earlier test would not fire the scroll events.
  const tab = await browser.newPage()
  // A long animation keeps preparePage waiting after its walk down the page.
  await tab.setContent(resizes + '<style>@keyframes fade { to { opacity: .5 } } section { animation: fade 60s }</style>')
  const script = readFileSync('dist/capture.js', 'utf8')
  const height = await tab.evaluate(`${script}
    (async () => {
      const run = preparePage(32000)
      await new Promise(done => setTimeout(done, 2000))
      window.restoreSheetPage()
      await run
      window.scrollTo(0, 900)
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))
      return document.documentElement.scrollHeight
    })()`)
  await tab.close()
  assert.equal(height, 2600)
})
