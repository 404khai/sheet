import { useEffect, useState } from 'react'
import {
  type Contributor, cacheContributors, fetchContributors, isFresh, pullRequestsBy, readContributors,
} from './contributors'
import { REPO } from './download'
import { rich, t } from './i18n'
import { Icon } from './icons'
import { GitHubMark } from './marks'
import { Sticker } from './sticker'
import './credits.css'

declare const __CONTRIBUTORS__: Contributor[]

function includeMissing(current: Contributor[], incoming: Contributor[]) {
  const known = new Set(current.map(person => person.login.toLowerCase()))
  const missing = incoming.filter(person => !known.has(person.login.toLowerCase()))
  return missing.length ? [...current, ...missing] : current
}

export function Credits() {
  const [people, setPeople] = useState(__CONTRIBUTORS__)

  useEffect(() => {
    const cached = readContributors()
    if (cached) setPeople(includeMissing(cached.people, __CONTRIBUTORS__))
    const controller = new AbortController()
    let loading = false
    function refresh() {
      if (loading || document.hidden || isFresh(readContributors())) return
      loading = true
      fetchContributors(controller.signal)
        .then(({ people, complete }) => {
          if (complete) cacheContributors(people)
          setPeople(current => complete ? people : includeMissing(current, people))
        })
        .catch(() => {})
        .finally(() => { loading = false })
    }
    refresh()
    const timer = setInterval(refresh, 60_000)
    document.addEventListener('visibilitychange', refresh)
    return () => {
      controller.abort()
      clearInterval(timer)
      document.removeEventListener('visibilitychange', refresh)
    }
  }, [])

  if (!people.length) return null
  return (
    <section className="credits" id="contributors" aria-labelledby="credits-title">
      <div className="credits-heading">
        <Sticker name="star">
          <svg viewBox="0 0 56 45" aria-hidden="true">
            <path d="M44 22 Q39 12 37 4 M29 30 Q20 22 12 19 M21 42 Q12 39 4 40" />
          </svg>
        </Sticker>
        <h2 id="credits-title">{rich('Meet our <mark>contributors.</mark>', { mark: (text) => (
          <span>{text}
          <svg viewBox="0 0 320 20" aria-hidden="true">
            <path d="M4 14C84 1 230 0 314 9C286 8 221 11 189 17" />
          </svg>
          </span>
        ) })}</h2>
        <Sticker name="heart">
          <svg viewBox="0 0 50 46" aria-hidden="true">
            <path d="M6 19 Q9 9 13 4 M19 27 Q28 15 37 11 M27 40 Q39 35 46 35" />
          </svg>
        </Sticker>
      </div>
      <ul aria-labelledby="credits-title">
        {people.map(({ login, avatar }) => (
          <li key={login}>
            <a href={pullRequestsBy(login)} aria-label={t('{0}’s pull requests', login)}>
              <img src={`${avatar}${avatar.includes('?') ? '&' : '?'}s=200`} width="92" height="92" loading="lazy" alt="" />
              <span aria-hidden="true">@{login}</span>
            </a>
          </li>
        ))}
      </ul>
      <a className="credits-join" href={REPO}>
        <GitHubMark /> {t('Contribute on GitHub')} <Icon name="arrow" />
      </a>
    </section>
  )
}
