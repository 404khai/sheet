import assert from 'node:assert/strict'
import { test } from 'node:test'
import { detectMacChip, detectPlatform, macDownload } from './download.ts'

const mac = { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', maxTouchPoints: 0 }
const latest = 'https://github.com/DeepanshuMishraa/sheet/releases/latest/download/'

test('Mac architecture hints select the matching latest DMG even with the same user agent', async () => {
  assert.equal(detectPlatform(mac), 'macOS')
  for (const [architecture, file] of [['arm', 'Sheet-macos-arm64.dmg'], ['x86', 'Sheet-macos-x64.dmg']]) {
    const userAgentData = { async getHighEntropyValues(hints) {
      assert.deepEqual(hints, ['architecture'])
      return { architecture }
    } }
    assert.equal(macDownload(await detectMacChip({ ...mac, userAgentData })), latest + file)
  }
})

test('inconclusive or denied hints leave the choice open even if the user agent says Intel', async () => {
  assert.equal(await detectMacChip(mac), null)
  for (const getHighEntropyValues of [
    async () => ({}),
    async () => ({ architecture: 'unknown' }),
    async () => { throw new Error('denied') },
    () => new Promise(() => {}),
  ]) {
    assert.equal(await detectMacChip({ ...mac, userAgentData: { getHighEntropyValues } }), null)
  }
})

test('an explicit arm64 user agent works without client hints', async () => {
  assert.equal(await detectMacChip({ ...mac, userAgent: 'Mozilla/5.0 (Macintosh; arm64 Mac OS X)' }), 'arm64')
})

test('iPad desktop mode and other systems stay out of the Mac download path', () => {
  assert.equal(detectPlatform({ ...mac, maxTouchPoints: 5 }), null)
  assert.equal(detectPlatform({ userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' }), 'Windows')
  assert.equal(detectPlatform({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' }), 'Linux')
  assert.equal(detectPlatform({ userAgent: 'Mozilla/5.0 (Linux; Android 13)' }), null)
})
