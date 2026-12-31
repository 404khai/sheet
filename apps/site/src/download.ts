export const REPO = 'https://github.com/DeepanshuMishraa/sheet'
export const RELEASES = `${REPO}/releases`
export const WEB_EDITOR = 'https://web.usesheet.xyz/'
export const WEB_CAPTURE = 'https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh'
export const platforms = ['macOS', 'Windows', 'Linux'] as const
export type Platform = typeof platforms[number]

type Browser = Pick<Navigator, 'userAgent' | 'maxTouchPoints'> & {
  userAgentData?: {
    getHighEntropyValues(hints: string[]): Promise<{ architecture?: string }>
  }
}

export function detectPlatform({ userAgent: ua, maxTouchPoints }: Browser = navigator): Platform | null {
  if (/Android|iPhone|iPad|iPod|CrOS/.test(ua) || (/Macintosh/.test(ua) && maxTouchPoints > 1)) return null
  if (/Windows/.test(ua)) return 'Windows'
  if (/Linux|X11/.test(ua)) return 'Linux'
  if (/Macintosh/.test(ua)) return 'macOS'
  return null
}

export const macChips = { arm64: 'Apple silicon', x64: 'Intel' } as const
export type MacChip = keyof typeof macChips
export const macChipIds = Object.keys(macChips) as MacChip[]

// "Intel Mac OS X" and "MacIntel" are also reported on Apple silicon.
// Ask only for architecture and leave the choice to the visitor if it is hidden.
export async function detectMacChip(browser: Browser = navigator): Promise<MacChip | null> {
  try {
    const hints = browser.userAgentData
    if (hints) {
      // A stalled hint must not leave the download controls disabled.
      const result = await Promise.race([
        hints.getHighEntropyValues(['architecture']),
        new Promise<null>(resolve => setTimeout(() => resolve(null), 500)),
      ])
      switch (result?.architecture?.toLowerCase()) {
        case 'arm': case 'arm64': case 'aarch64': return 'arm64'
        case 'x86': case 'x86_64': case 'x64': case 'amd64': return 'x64'
      }
    }
  } catch {
    // The browser may decline a high-entropy hint.
  }
  if (/\b(?:arm64|aarch64|apple silicon)\b/i.test(browser.userAgent)) return 'arm64'
  return null
}

const macFiles = { arm64: 'Sheet-macos-arm64.dmg', x64: 'Sheet-macos-x64.dmg' }

export function macDownload(chip: MacChip) {
  return `${RELEASES}/latest/download/${macFiles[chip]}`
}

const appImage = 'Sheet-linux-x64.AppImage'
const files = {
  macOS: { arm64: [macFiles.arm64, 'Sheet.dmg'], x64: [macFiles.x64] },
  Windows: ['Sheet-windows-x64.zip', 'Sheet-windows-x64.exe'],
  Linux: [appImage, 'Sheet-linux-x64.tar.gz'],
}

export async function getRelease() {
  const response = await fetch('https://api.github.com/repos/DeepanshuMishraa/sheet/releases/latest', {
    signal: AbortSignal.timeout(5000),
  })
  if (!response.ok) throw new Error('Open GitHub to choose a build.')
  const { tag_name, assets } = await response.json()
  const names = new Set(assets.map((asset: { name: string }) => asset.name))
  const url = (file: string) => `${RELEASES}/download/${encodeURIComponent(tag_name)}/${file}`
  return {
    version: String(tag_name),
    native: names.has('sheet-macos.json') || names.has('Sheet-windows-x64.zip') || files.Linux.some(file => names.has(file)),
    url,
    linuxAppImage: (ua: string) => names.has(appImage) && /\b(x86_64|amd64|x64)\b/i.test(ua) ? url(appImage) : null,
    file: (platform: Platform, chip: MacChip) =>
      (platform === 'macOS' ? files.macOS[chip] : files[platform]).find((name) => names.has(name)),
  }
}
