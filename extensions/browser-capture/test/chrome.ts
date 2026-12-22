import { readFileSync } from 'node:fs'
import puppeteer, { type Page } from 'puppeteer-core'

export function launch() {
  return puppeteer.launch({
    ...(process.env.SHEET_CHROME ? { executablePath: process.env.SHEET_CHROME } : { channel: 'chrome' as const }),
    pipe: true,
    enableExtensions: true,
    defaultViewport: null,
    args: ['--window-size=1280,900'],
  })
}

const script = readFileSync('dist/capture.js', 'utf8')

export async function measure(page: Page, fullPage = false, preparePixels = false): Promise<Snapshot> {
  const result = await page.evaluate(`${script}\nmeasurePage(${fullPage}, ${preparePixels})`) as Awaited<ReturnType<typeof measurePage>>
  if ('error' in result) throw Error(result.error)
  return result
}
