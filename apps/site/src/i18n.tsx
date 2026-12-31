import { Fragment, type ReactNode } from 'react'
import { messages } from './messages'
import { homePaths, homeTitle, languages, type Language, type LanguageName } from './pages'

const STORAGE_KEY = 'sheet-site:language'

export type Message = keyof typeof messages

const names = Object.keys(languages) as LanguageName[]
const columns = { ko: 0, ja: 1, 'zh-Hans': 2 } as const

// The build renders one document at a time. In the browser the URL selects
// that same translation before hydration, including on a shared deep link.
let language: Language = 'en'

export function setPageLanguage(id: Language) {
  language = id
}

export function applyLanguage() {
  const path = location.pathname.replace(/\/?$/, '/')
  const ids = Object.values(languages)
  language = ids.find(id => homePaths[id] === path) ?? 'en'
  if (path === '/') {
    try {
      const stored = localStorage.getItem(STORAGE_KEY)
      const saved = ids.find(id => id === stored)
      if (saved && saved !== 'en') {
        location.replace(homePaths[saved] + location.search + location.hash)
        return false
      }
    } catch {}
  }
  if (import.meta.env.DEV) {
    document.documentElement.lang = language
    document.title = t(homeTitle)
  }
  return true
}

export function chooseLanguage(name: LanguageName) {
  const next = languages[name]
  try {
    localStorage.setItem(STORAGE_KEY, next)
  } catch {}
  if (language !== next) location.replace(homePaths[next] + location.search + location.hash)
}

export function languageName(): LanguageName {
  return names.find(name => languages[name] === language) ?? 'English'
}

/** The message in the chosen language. Call it while rendering. */
export function t(message: Message, ...values: (string | number)[]): string {
  const text = language === 'en' ? message.replace(/#\w+$/, '') : messages[message][columns[language]]
  return text.replace(/\{(\d)\}/g, (_, index) => String(values[Number(index)]))
}

/** As `t`, for a message with tags: `<name>` is drawn by `tags.name`, `<b>` and `<br>` as they are. */
export function rich(message: Message, tags: Record<string, (text: string) => ReactNode> = {}): ReactNode {
  return t(message).split(/(<br>|<\w+>.*?<\/\w+>)/).map((part, index) => {
    if (part === '<br>') return <br key={index} />
    const [, name, text] = part.match(/^<(\w+)>(.*)<\/\w+>$/) ?? []
    if (!name) return part
    return name === 'b' ? <strong key={index}>{text}</strong> : <Fragment key={index}>{tags[name](text)}</Fragment>
  })
}
