import { Fragment, useSyncExternalStore, type ReactNode } from 'react'
import { messages } from './messages'

const STORAGE_KEY = 'sheet-site:language'

export const languages = { English: 'en', 한국어: 'ko', 日本語: 'ja', 简体中文: 'zh-Hans' } as const
export type LanguageName = keyof typeof languages
type Language = typeof languages[LanguageName]
export type Message = keyof typeof messages

const names = Object.keys(languages) as LanguageName[]
const columns = { ko: 0, ja: 1, 'zh-Hans': 2 } as const
const listeners = new Set<() => void>()

let language: Language = readStored()

function readStored(): Language {
  try {
    const value = localStorage.getItem(STORAGE_KEY)
    return Object.values(languages).find((id) => id === value) ?? 'en'
  } catch {
    return 'en'
  }
}

/** Puts the language on the document, which fonts, line breaks and screen readers go by. */
export function applyLanguage() {
  document.documentElement.lang = language
  document.title = t('Sheet | The open-source alternative to Figma and Paper')
  document.querySelector('meta[name="description"]')?.setAttribute('content',
    t('Design interfaces offline on macOS, Windows, and Linux. Import Figma and Paper designs, edit with AI agents, and track changes in Git. Free, with no account required.'))
}

export function chooseLanguage(name: LanguageName) {
  language = languages[name]
  applyLanguage()
  try {
    localStorage.setItem(STORAGE_KEY, language)
  } catch {
    // Private mode: the pick lasts for this visit only.
  }
  listeners.forEach((listener) => listener())
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

/** Renders the caller, and so everything under it, again when the language changes. */
export function useLanguage(): LanguageName {
  const id = useSyncExternalStore(subscribe, () => language)
  return names.find((name) => languages[name] === id) ?? 'English'
}

/** The message in the chosen language. Call it while rendering, under `useLanguage`. */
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
