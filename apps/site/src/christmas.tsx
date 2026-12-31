import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { t } from './i18n'
import { christmasEnds, isChristmasWeek } from './theme'
import { makeDrifts, snowfall } from './snow'
import './christmas.css'

export function Christmas() {
  const [active, setActive] = useState(isChristmasWeek)
  const [paused, setPaused] = useState(false)
  const [still, setStill] = useState(() => import.meta.env.SSR || matchMedia('(prefers-reduced-motion: reduce)').matches)
  const canvas = useRef<HTMLCanvasElement>(null)
  const drifts = useRef<ReturnType<typeof makeDrifts>>([])

  useLayoutEffect(() => {
    if (!active) return
    const motion = matchMedia('(prefers-reduced-motion: reduce)')
    const change = () => setStill(motion.matches)
    motion.addEventListener('change', change)
    const end = window.setTimeout(() => setActive(false), christmasEnds - Date.now())
    document.documentElement.classList.add('christmas')
    drifts.current = makeDrifts()
    return () => {
      window.clearTimeout(end)
      motion.removeEventListener('change', change)
      document.documentElement.classList.remove('christmas')
      drifts.current.forEach(({ cap }) => cap.remove())
    }
  }, [active])

  useEffect(() => {
    if (canvas.current) return snowfall(canvas.current, drifts.current)
  }, [active, paused, still])

  if (!active || still) return null
  const label = t(paused ? 'Resume snowfall' : 'Pause snowfall')
  return (
    <>
      <button className="icon-button snow-toggle" aria-label={label} title={label} onClick={() => setPaused(!paused)}>
        <svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          {[0, 60, 120].map((angle) => (
            <path key={angle} transform={`rotate(${angle} 12 12)`} d="M12 2v20M9 4l3 3 3-3M9 20l3-3 3 3" />
          ))}
          {paused && <path d="m3 3 18 18" strokeWidth="2.5" />}
        </svg>
      </button>
      {!paused && createPortal(<canvas className="snowfall" aria-hidden="true" ref={canvas} />, document.body)}
    </>
  )
}
