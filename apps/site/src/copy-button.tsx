import { useEffect, useState } from 'react'
import { t } from './i18n'
import { playSound, prepareCopySound } from './sounds'
import { Icon } from './icons'

export function CopyButton({ text, label, keycap = false }: { text: string; label: string; keycap?: boolean }) {
  const [status, setStatus] = useState<'Copied' | 'Copy failed' | null>(null)

  useEffect(() => {
    if (!status) return
    const timer = window.setTimeout(() => setStatus(null), 1800)
    return () => window.clearTimeout(timer)
  }, [status])

  const copy = async () => {
    prepareCopySound()
    try {
      await navigator.clipboard.writeText(text)
    } catch {
      setStatus('Copy failed')
      playSound('error')
      return
    }
    setStatus('Copied')
    playSound('success')
  }

  return (
    <button
      className={keycap ? 'copy-key' : 'copy-button'}
      onClick={copy}
      data-copied={status === 'Copied'}
      data-response={status ?? undefined}
    >
      {keycap
        ? <img src="/art/stickers/command.webp" loading="lazy" draggable={false} alt="" />
        : <span className="copy-symbols"><Icon name="copy" /><Icon name="check" /></span>}
      <span aria-live="polite"><span className="copy-text" key={status ?? label}>{status ? t(status) : label}</span></span>
    </button>
  )
}
