import assert from 'node:assert/strict'
import { launch, measure } from './chrome.ts'

const browser = await launch()
try {
  const page = await browser.newPage()
  await page.setViewport({ width: 1280, height: 900 })
  const row = '<article style="height:36px;background:#fafafa"><b>Editable</b> text</article>'
  const cases = [
    ['Viewport', row.repeat(20), false],
    ['Long feed', row.repeat(5000), false],
    ['Full page', row.repeat(300), true],
    ['Wrapped text', `<p style="width:300px">${'Browser capture '.repeat(3000)}</p>`, false],
  ] as const
  console.log(await browser.version(), '· 1280×900 · 3 warmups + 20 samples · measure and transfer')
  for (const [name, html, full] of cases) {
    await page.setContent(`<!doctype html><style>body{margin:0}</style>${html}`)
    const first = await measure(page, full)
    const runs = first.layers.filter(l => l.text).length
    assert.ok(runs > 0)
    const times = []
    for (let i = 0; i < 22; i++) {
      const start = performance.now()
      const result = await measure(page, full)
      if (i >= 2) times.push(performance.now() - start)
      assert.equal(result.layers.length, first.layers.length)
    }
    times.sort((a, b) => a - b)
    console.log(`${name}: ${first.layers.length} layers, ${runs} text runs, ${Buffer.byteLength(JSON.stringify(first))} bytes, median ${((times[9] + times[10]) / 2).toFixed(1)} ms, p95 ${times[18].toFixed(1)} ms`)
  }
} finally {
  await browser.close()
}
