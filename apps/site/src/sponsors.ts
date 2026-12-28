export type Profile = { name: string; github: string; x: string }
export type Sponsor = Profile & { id: number }
export type SponsorFeed = { people: Sponsor[]; enabled: boolean; test: boolean }
export type PurchaseStatus = 'pending' | 'failed' | 'active' | 'revoked' | 'tested'

export const githubHandle = /^@?(?=.{1,39}$)[a-zA-Z0-9](?:-?[a-zA-Z0-9])*$/
export const xHandle = /^@?[a-zA-Z0-9_]{1,15}$/
export const minimumCents = 500

export function readProfile(value: unknown): Profile | null {
  if (!value || typeof value !== 'object') return null
  const { name, github = '', x = '' } = value as Partial<Profile>
  if (typeof name !== 'string' || !name.trim() || name.length > 40 || /[\p{Cc}\p{Bidi_Control}]/u.test(name)) return null
  if (typeof github !== 'string' || (github && !githubHandle.test(github))) return null
  if (typeof x !== 'string' || (x && !xHandle.test(x))) return null
  return { name: name.trim(), github: github.replace(/^@/, ''), x: x.replace(/^@/, '') }
}
