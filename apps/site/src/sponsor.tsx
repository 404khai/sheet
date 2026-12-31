import { useEffect, useRef, useState, type FormEvent } from 'react'
import { createPortal } from 'react-dom'
import { t } from './i18n'
import { playSound } from './sounds'
import { Icon } from './icons'
import { GitHubMark } from './marks'
import { githubHandle, minimumCents, readProfile, xHandle, type Profile, type PurchaseStatus, type Sponsor, type SponsorFeed } from './sponsors'
import './sponsor.css'

function useSponsors() {
  const [feed, setFeed] = useState<SponsorFeed>()
  useEffect(() => {
    const fallback = new AbortController()
    let socket: WebSocket | undefined
    let retry: number
    let delay = 1000
    function connect() {
      if (socket) return
      const url = new URL('/api/sponsors', location.href)
      url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
      socket = new WebSocket(url)
      socket.onmessage = event => {
        setFeed(JSON.parse(event.data))
        delay = 1000
      }
      socket.onclose = () => {
        socket = undefined
        fetch('/api/sponsors', { signal: fallback.signal })
          .then(response => response.ok ? response.json() : null)
          .then(data => { if (!socket && data) setFeed(data) })
          .catch(() => {})
        retry = window.setTimeout(connect, delay)
        delay = Math.min(delay * 2, 30_000)
      }
    }
    function disconnect() {
      clearTimeout(retry)
      if (!socket) return
      socket.onclose = null
      socket.close()
      socket = undefined
    }
    connect()
    window.addEventListener('pagehide', disconnect)
    window.addEventListener('pageshow', connect)
    return () => {
      fallback.abort()
      disconnect()
      window.removeEventListener('pagehide', disconnect)
      window.removeEventListener('pageshow', connect)
    }
  }, [])
  return feed
}

function Avatar({ person }: { person: Sponsor }) {
  const [attempt, setAttempt] = useState(0)
  const { name, github, x } = person
  const portrait = [
    github && `https://github.com/${github}.png?size=96`,
    x && `https://unavatar.io/x/${x}?fallback=false`,
  ].filter(Boolean)[attempt]
  return (
    <span className="sponsor-avatar" aria-hidden="true">
      {portrait
        ? <img src={portrait} referrerPolicy="no-referrer" alt="" onError={() => setAttempt(attempt + 1)} />
        : <span>{Array.from(name)[0].toUpperCase()}</span>}
    </span>
  )
}

function Heart() {
  return (
    <span className="sponsor-heart" aria-hidden="true">
      <img src="/art/stickers/heart.webp" alt="" />
      <svg viewBox="0 0 24 22" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round">
        <path d="M3 9 6 2M11 13l9-7M15 20l7-1" />
      </svg>
    </span>
  )
}

export function SponsorButton() {
  const [dialog, setDialog] = useState<string>()
  const feed = useSponsors()
  useEffect(() => {
    if (location.hash.startsWith('#sponsor=')) {
      setDialog(location.hash.match(/^#sponsor=([a-f0-9-]{36}|cancelled)$/)?.[1])
      history.replaceState(null, '', location.pathname + location.search)
    }
  }, [])
  if (!dialog && feed && !feed.enabled && !feed.test) return null
  return (
    <>
      <button data-ruido="open" className="sponsor-button" aria-label={t('Sponsor Sheet')} aria-haspopup="dialog" onClick={() => setDialog('form')}>
        {feed?.people.length ? <span className="sponsor-faces">
          {feed.people.map(person => (
            <span className="sponsor-face" key={person.id}>
              <Avatar person={person} />
              <span className="sponsor-tip" dir="auto">{person.name}</span>
            </span>
          ))}
        </span> : <Heart />}
        {t('Sponsor Sheet')}
        {feed?.people.length ? <Heart /> : <Icon name="next" />}
      </button>
      {dialog && createPortal(
        <SponsorDialog receipt={dialog} onClose={() => {
          playSound('close')
          setDialog(undefined)
        }} feed={feed} />,
        document.body,
      )}
    </>
  )
}

function Murmur() {
  return (
    <a className="sponsor-product" href="https://murmur.dipxsy.app/" target="_blank" rel="noopener noreferrer">
      <img src="/art/murmur-summer.webp" alt="" width="44" height="44" />
      <span><strong>Murmur Pro</strong>{t('Lifetime access, sent to your checkout email')}</span>
    </a>
  )
}

function Receipt({ receipt, close }: { receipt: string; close: () => void }) {
  const [status, setStatus] = useState<PurchaseStatus | 'unknown' | 'cancelled'>(receipt === 'cancelled' ? 'cancelled' : 'pending')
  useEffect(() => {
    if (receipt === 'cancelled') return
    const controller = new AbortController()
    let timer: number
    let attempts = 0
    async function check() {
      try {
        const response = await fetch(`/api/sponsors/status/${receipt}`, { signal: controller.signal })
        if (!response.ok) throw new Error()
        const { status } = await response.json()
        setStatus(status)
        if (status !== 'pending') return
      } catch {
        if (controller.signal.aborted) return
        setStatus('unknown')
      }
      if (++attempts < 30) timer = window.setTimeout(check, 5000)
    }
    check()
    return () => { controller.abort(); clearTimeout(timer) }
  }, [receipt])

  const paid = status === 'active' || status === 'tested'
  const messages = {
    pending: t('We’re waiting for Dodo Payments to confirm your payment. You can close this window.'),
    unknown: t('We couldn’t verify this checkout. Check your email for a receipt before paying again.'),
    cancelled: t('Checkout was cancelled.'),
    failed: t('Payment didn’t go through. You can start a new checkout.'),
    revoked: t('This purchase is no longer active.'),
    active: t('We’ll send Murmur Pro access to the email you used at checkout.'),
    tested: t('Test payment confirmed.'),
  }
  return (
    <div className="sponsor-thanks" aria-live="polite">
      {paid && <Heart />}
      <h2 tabIndex={-1} id="sponsor-title">{paid ? t('Thank you!') : t('Sponsor Sheet')}</h2>
      <p>{messages[status]}</p>
      <button className="button primary" onClick={close}>{t('Done')}</button>
    </div>
  )
}

const dollars = (cents: number) => '$' + (cents / 100).toFixed(cents % 100 ? 2 : 0)

function SponsorDialog({ onClose, receipt, feed }: { onClose: () => void; receipt: string; feed?: SponsorFeed }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [quote, setQuote] = useState<{ minimumCents: number; test: boolean }>()
  const [amount, setAmount] = useState<string>()
  const [custom, setCustom] = useState(false)
  const [person, setPerson] = useState<Profile>({ name: '', github: '', x: '' })
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const minimum = quote?.minimumCents ?? minimumCents
  const presets = [minimum, ...[1000, 2500, 5000, 10000].filter(value => value > minimum)].slice(0, 3)
  const cents = amount === undefined ? minimum : Math.round(Number(amount) * 100)
  const enabled = feed?.enabled ?? !!quote
  const test = feed?.test ?? quote?.test
  const tooLow = amount !== '' && cents < minimum

  useEffect(() => {
    if (receipt !== 'form') return
    const controller = new AbortController()
    // Opening the form never waits for the live avatar connection. The Worker
    // also checks the product price again when creating the hosted checkout.
    fetch('/api/sponsors/pricing', { signal: controller.signal })
      .then(response => response.ok ? response.json() : null)
      .then(data => { if (data) setQuote(current => current ?? data) })
      .catch(() => {})
    return () => controller.abort()
  }, [receipt])

  useEffect(() => {
    const element = dialog.current
    if (element && !element.open) element.showModal()
    element?.querySelector('h2')?.focus()
    const restore = () => setBusy(false)
    window.addEventListener('pageshow', restore)
    return () => window.removeEventListener('pageshow', restore)
  }, [])

  async function checkout(event: FormEvent) {
    event.preventDefault()
    if (busy || !enabled || tooLow) return
    const profile = readProfile(person)
    if (!profile) return setError(t('Check your display name and handles.'))
    setBusy(true)
    setError('')
    try {
      const response = await fetch('/api/sponsors/checkout', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ profile, cents }),
        signal: AbortSignal.timeout(18_000),
      })
      if (response.status === 422) {
        const { minimumCents } = await response.json()
        setCustom(true)
        setAmount(String(cents / 100))
        setQuote({ minimumCents, test: !!test })
        setBusy(false)
        return
      }
      if (!response.ok) throw new Error()
      const { url } = await response.json()
      if (dialog.current?.open) location.assign(url)
    } catch {
      setBusy(false)
      setError(t('Checkout couldn’t start. Try again in a minute.'))
    }
  }

  return (
    <dialog
      className="download-dialog sponsor-dialog" ref={dialog} aria-labelledby="sponsor-title" onClose={onClose}
      onClick={event => { if (event.target === event.currentTarget) dialog.current?.close() }}
    >
      <div>
        <button className="icon-button close-dialog" aria-label={t('Close')} onClick={() => dialog.current?.close()}>
          <Icon name="close" />
        </button>
        {receipt !== 'form'
          ? <Receipt receipt={receipt} close={() => dialog.current?.close()} />
          : <form onSubmit={checkout}>
            <h2 tabIndex={-1} id="sponsor-title">{t('Sponsor Sheet')} <Heart /></h2>
            <p>{t('Help cover the Apple Developer membership so we can notarize Sheet for Mac.')}</p>
            <Murmur />
            <fieldset>
              <legend>{t('One-time amount')}</legend>
              <div className="sponsor-amounts">
                {presets.map(value => (
                  <button
                    key={value} type="button" data-ruido="select" aria-pressed={!custom && value === cents}
                    onClick={() => { setCustom(false); setAmount(String(value / 100)) }}
                  >{dollars(value)}</button>
                ))}
                <label data-selected={custom}>
                  {custom && '$'}
                  <input aria-label={t('Custom amount in USD')} type="number" inputMode="decimal"
                    min={minimum / 100} max={Number.MAX_SAFE_INTEGER / 100} step="0.01"
                    placeholder={t('Other')} required={custom} value={custom ? amount : ''}
                    onChange={event => { setCustom(true); setAmount(event.target.value) }} />
                </label>
              </div>
              {tooLow && <p className="sponsor-note" role="alert">{t('Choose at least {0}.', dollars(minimum))}</p>}
            </fieldset>
            <label>
              {t('Display name')}
              <input required autoComplete="nickname" maxLength={40} placeholder={t('Your name')} value={person.name}
                onChange={event => setPerson({ ...person, name: event.target.value })} />
            </label>
            <div className="sponsor-socials">
              <label>
                GitHub <small>{t('Optional')}</small>
                <span><GitHubMark /><input placeholder="@username" pattern={githubHandle.source} maxLength={40}
                  value={person.github} onChange={event => setPerson({ ...person, github: event.target.value })} /></span>
              </label>
              <label>
                X <small>{t('Optional')}</small>
                <span><svg className="mark" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                  <path fillRule="evenodd" d="M2 2h6.4l5.2 7.1L19.7 2H22l-7.3 8.6L23 22h-6.4l-5.8-7.9L4 22H1.7l8-9.4zM5.2 3.6l12.2 16.8h2.4L7.6 3.6z" />
                </svg><input placeholder="@username" pattern={xHandle.source} maxLength={16}
                  value={person.x} onChange={event => setPerson({ ...person, x: event.target.value })} /></span>
              </label>
            </div>
            <p className="sponsor-note">{t('Your name, avatar and handles will be public on Sheet.')}</p>
            <button type="submit" data-ruido="tap" className="button primary checkout-continue" disabled={!enabled || busy || tooLow}>
              {busy ? t('Opening checkout…') : t('Continue')}
              <span aria-hidden="true"><Icon name="arrow" /></span>
            </button>
            {error && <p role="alert">{error}</p>}
            {(test || feed?.enabled === false) && <p className="sponsor-note checkout-note">{enabled
              ? t('Dodo test mode. No real charges or Pro access.')
              : t('Checkout is unavailable until Dodo Payments is configured.')}</p>}
          </form>}
      </div>
    </dialog>
  )
}
