import { useEffect, useState } from 'react'

/** Pause animated samples on a reduced-motion preference, even if it changes mid-visit. */
export function usePaused() {
  const [paused, setPaused] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches)
  useEffect(() => {
    const query = matchMedia('(prefers-reduced-motion: reduce)')
    const update = () => setPaused(query.matches)
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])
  return [paused, setPaused] as const
}
