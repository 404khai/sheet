export const REPO = 'https://github.com/DeepanshuMishraa/sheet'
export const RELEASES = `${REPO}/releases`
export const platforms = ['macOS', 'Windows', 'Linux'] as const
export type Platform = typeof platforms[number]

export function detectPlatform(): Platform | null {
  const ua = navigator.userAgent
  if (/Android|iPhone|iPad|iPod|CrOS/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) return null
  if (/Windows/.test(ua)) return 'Windows'
  if (/Linux|X11/.test(ua)) return 'Linux'
  if (/Macintosh/.test(ua)) return 'macOS'
  return null
}

const files = {
  macOS: ['Sheet.dmg', 'Sheet-macos-arm64.dmg'],
  Windows: ['Sheet-windows-x64.zip', 'Sheet-windows-x64.exe'],
  Linux: ['Sheet-linux-x64.tar.gz', 'Sheet-linux-x64.AppImage'],
}

export async function getRelease() {
  const response = await fetch('https://api.github.com/repos/DeepanshuMishraa/sheet/releases/latest', {
    signal: AbortSignal.timeout(5000),
  })
  if (!response.ok) throw new Error('Open GitHub to choose a build.')
  const { tag_name, assets } = await response.json()
  const names = new Set(assets.map((asset: { name: string }) => asset.name))
  return {
    version: String(tag_name),
    native: names.has('sheet-macos.json') || names.has('Sheet-windows-x64.zip') || names.has('Sheet-linux-x64.tar.gz'),
    file: (platform: Platform) => files[platform].find((name) => names.has(name)),
  }
}
