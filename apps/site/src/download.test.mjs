import assert from 'node:assert/strict'
import { test } from 'node:test'
import { detectMacChip, detectPlatform, getRelease, macDownload } from './download.ts'

const mac = { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', maxTouchPoints: 0 }
const latest = 'https://github.com/DeepanshuMishraa/sheet/releases/latest/download/'

test('Linux switches to the AppImage only once the release includes it', async t => {
  const linux = 'Mozilla/5.0 (X11; Linux x86_64)'
  const archive = 'Sheet-linux-x64.tar.gz'
  const image = 'Sheet-linux-x64.AppImage'
  const assets = [{ name: archive }]
  t.mock.method(globalThis, 'fetch', async () => Response.json({ tag_name: 'v1.8.0', assets }))
  const current = await getRelease()
  assert.equal(current.file('Linux', 'arm64'), archive)
  assert.equal(current.linuxAppImage(linux), null)

  assets.push({ name: image })
  assert.equal((await getRelease()).file('Linux', 'arm64'), image)
  assets.shift()
  const next = await getRelease()
  assert.equal(next.native, true)
  assert.equal(next.file('Linux', 'x64'), image)
  assert.equal(next.linuxAppImage(linux), 'https://github.com/DeepanshuMishraa/sheet/releases/download/v1.8.0/' + image)
  assert.equal(next.linuxAppImage('Mozilla/5.0 (X11; Linux aarch64)'), null)
})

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
