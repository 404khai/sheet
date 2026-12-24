import { REPO } from './download.ts'

const API = `https://api.github.com/repos${new URL(REPO).pathname}`
const CACHE_KEY = 'sheet-site:contributors:v2'
const FRESH_MS = 5 * 60_000
const excluded = new Set(['claude', 'capy', 'capy-ai', 'lassejlv'])

type Account = { login: string; avatar_url: string }
type Committer = Account & { contributions: number }
type Issue = { user: Account | null; pull_request?: { merged_at: string | null } }
export type Contributor = { login: string; avatar: string; score: number }
type Cached = { at: number; people: Contributor[] }

const credited = ({ login }: { login: string }) => !excluded.has(login.toLowerCase().replace(/\[bot\]$/, ''))

async function getPages<T>(path: string, signal: AbortSignal) {
  const url = new URL(`${API}/${path}`)
  url.searchParams.set('per_page', '100')
  const all: T[] = []
  for (let page = 1; ; page++) {
    url.searchParams.set('page', String(page))
    const response = await fetch(url, { signal })
    if (!response.ok) throw new Error(`GitHub answered ${response.status}.`)
    const batch: T[] = await response.json()
    all.push(...batch)
    if (batch.length < 100) return all
  }
}

export function readContributors(): Cached | null {
  try {
    const cached = JSON.parse(localStorage.getItem(CACHE_KEY) ?? 'null')
    return Array.isArray(cached?.people) ? { at: cached.at, people: cached.people.filter(credited) } : null
  } catch {
    return null
  }
}

export const isFresh = (cached: Cached | null) => !!cached && Date.now() - cached.at < FRESH_MS

export async function fetchContributors(signal: AbortSignal) {
  const [committers, issues] = await Promise.all([
    getPages<Committer>('contributors', signal).catch(() => null),
    getPages<Issue>('issues?state=closed', signal).catch(() => null),
  ])
  signal.throwIfAborted()
  const people = new Map<string, Contributor>()
  for (const account of committers ?? []) {
    if (!credited(account)) continue
    const { login, avatar_url, contributions } = account
    people.set(login.toLowerCase(), { login, avatar: avatar_url, score: contributions })
  }
  const merges = new Map<string, number>()
  for (const { user, pull_request } of issues ?? []) {
    if (!pull_request?.merged_at || !user || !credited(user)) continue
    const key = user.login.toLowerCase()
    const count = (merges.get(key) ?? 0) + 1
    merges.set(key, count)
    const score = Math.max(people.get(key)?.score ?? 0, count)
    people.set(key, { login: user.login, avatar: user.avatar_url, score })
  }
  return {
    complete: committers !== null && issues !== null,
    people: [...people.values()].sort((a, b) => b.score - a.score || a.login.localeCompare(b.login)),
  }
}

export function cacheContributors(people: Contributor[]) {
  try {
    localStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), people }))
  } catch {}
}

export const pullRequestsBy = (login: string) =>
  `${REPO}/pulls?q=${encodeURIComponent(`is:pr author:${login}`)}`
