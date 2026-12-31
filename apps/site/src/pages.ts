export const origin = 'https://usesheet.xyz'

export const languages = { English: 'en', 한국어: 'ko', 日本語: 'ja', 简体中文: 'zh-Hans' } as const
export type LanguageName = keyof typeof languages
export type Language = typeof languages[LanguageName]
export const homePaths = { en: '/', ko: '/ko/', ja: '/ja/', 'zh-Hans': '/zh-hans/' } as const

export const homeTitle = 'Sheet | Free, open-source alternative to Figma and Paper'
export const homeDescription = 'Design UI offline on macOS, Windows and Linux. Import Figma and Paper files, edit with AI agents over MCP and track designs in Git. No account required.'

export const guides = {
  figma: { path: '/figma-alternative/', label: 'Figma alternative' },
  paper: { path: '/paper-alternative/', label: 'Paper alternative' },
  mcp: { path: '/design-mcp-server/', label: 'Design with MCP' },
  git: { path: '/git-for-designers/', label: 'Git for designers' },
} as const
export type GuideId = keyof typeof guides
