import { useEffect, useState } from 'react'
import { getContributors, isFresh, pullRequestsBy, readContributors } from './contributors'
import './credits.css'

export function Credits() {
  const [people, setPeople] = useState(() => readContributors()?.people ?? [])

  useEffect(() => {
    const controller = new AbortController()
    let loading = false
    function refresh() {
      if (loading || document.hidden || isFresh(readContributors())) return
      loading = true
      getContributors(controller.signal)
        .then(setPeople)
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
    <footer className="credits">
      <h2 id="credits-title">Made by our contributors</h2>
      <ul aria-labelledby="credits-title">
        {people.map(({ login, avatar }) => (
          <li key={login}>
            <a href={pullRequestsBy(login)} aria-label={`${login}'s pull requests`}>
              <img src={`${avatar}${avatar.includes('?') ? '&' : '?'}s=88`} width="44" height="44" loading="lazy" alt="" />
              <span aria-hidden="true">{login}</span>
            </a>
          </li>
        ))}
      </ul>
    </footer>
  )
}
