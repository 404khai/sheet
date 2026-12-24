import { REPO } from './download'

const API = 'https://api.github.com'
const NAME = new URL(REPO).pathname.slice(1)
const CACHE_KEY = 'sheet-site:contributors'
const FRESH_MS = 5 * 60_000
const excluded = new Set(['claude', 'capy', 'capy-ai', 'cursoragent', 'cursor', 'lasseglv'])

type Account = { login: string; avatar_url: string; type: string }
export type Contributor = { login: string; avatar: string; score: number }
type Cached = { at: number; people: Contributor[] }

const credited = ({ login, type }: Account) =>
  type === 'User' && !excluded.has(login.toLowerCase())

async function getJson(path: string, signal: AbortSignal) {
  const response = await fetch(`${API}${path}`, { signal })
  if (!response.ok) throw new Error(`GitHub answered ${response.status}.`)
  return response.json()
}

async function getCommitters(signal: AbortSignal) {
  const all: (Account & { contributions: number })[] = []
  for (let page = 1; ; page++) {
    const batch = await getJson(`/repos/${NAME}/contributors?per_page=100&page=${page}`, signal)
    all.push(...batch)
    if (batch.length < 100) return all
  }
}

async function getMergedAuthors(signal: AbortSignal) {
  const query = encodeURIComponent(`repo:${NAME} is:pr is:merged`)
  const all: Account[] = []
  for (let page = 1; page <= 10; page++) {
    const { items } = await getJson(`/search/issues?q=${query}&per_page=100&page=${page}`, signal)
    all.push(...items.map((item: { user: Account | null }) => item.user).filter(Boolean))
    if (items.length < 100) break
  }
  return all
}

export function readContributors(): Cached | null {
  try {
    const cached = JSON.parse(localStorage.getItem(CACHE_KEY) ?? 'null')
    return Array.isArray(cached?.people) ? cached : null
  } catch {
    return null
  }
}

export const isFresh = (cached: Cached | null) => !!cached && Date.now() - cached.at < FRESH_MS

export async function getContributors(signal: AbortSignal): Promise<Contributor[]> {
  const [committers, merged] = await Promise.all([
    getCommitters(signal),
    getMergedAuthors(signal).catch(() => [] as Account[]),
  ])
  const people = new Map<string, Contributor>()
  for (const account of committers.filter(credited)) {
    people.set(account.login, { login: account.login, avatar: account.avatar_url, score: account.contributions })
  }
  const merges = new Map<string, number>()
  for (const account of merged.filter(credited)) {
    const count = (merges.get(account.login) ?? 0) + 1
    merges.set(account.login, count)
    const score = Math.max(people.get(account.login)?.score ?? 0, count)
    people.set(account.login, { login: account.login, avatar: account.avatar_url, score })
  }
  const ranked = [...people.values()].sort((a, b) => b.score - a.score || a.login.localeCompare(b.login))
  try {
    localStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), people: ranked }))
  } catch {}
  return ranked
}

export const pullRequestsBy = (login: string) =>
  `${REPO}/pulls?q=${encodeURIComponent(`is:pr author:${login}`)}`
