import { useEffect, useState, useSyncExternalStore } from 'react'
import { useReducedMotion as useMotionPreference } from 'motion/react'

const subscribe = () => () => {}

// The first browser render must match the generated HTML, even for visitors
// with OS-specific settings. React rechecks the snapshot after hydration.
export function useHydrated() {
  return useSyncExternalStore(subscribe, () => true, () => false)
}

export function useReducedMotion() {
  const reduced = useMotionPreference()
  return useHydrated() && !!reduced
}

/** Pause animated samples on a reduced-motion preference, even if it changes mid-visit. */
export function usePaused() {
  const [paused, setPaused] = useState(() => !import.meta.env.SSR && matchMedia('(prefers-reduced-motion: reduce)').matches)
  useEffect(() => {
    const query = matchMedia('(prefers-reduced-motion: reduce)')
    const update = () => setPaused(query.matches)
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])
  return [paused, setPaused] as const
}
