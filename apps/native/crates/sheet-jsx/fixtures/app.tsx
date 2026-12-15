import type { ReactNode } from 'react'
import { WindowControls } from './window-controls'

function Reveal({ children, delay = 0 }: { children: ReactNode; delay?: number }) {
  const [ref, seen] = useInView<HTMLDivElement>()
  return (
    <div ref={ref} className="reveal" data-seen={seen} style={{ transitionDelay: `${delay}ms` }}>
      {children}
    </div>
  )
}

function AppWindow({
  platform,
  title,
  columns,
  children,
}: {
  platform: Platform
  title: string
  columns: 2 | 3
  children: ReactNode
}) {
  return (
    <div className="window" data-os={platform}>
      <div className="window-bar">
        <WindowControls platform={platform} />
        <span className="window-title">{title}</span>
      </div>
      <div className="window-body" data-columns={columns}>
        {children}
      </div>
    </div>
  )
}

function PlatformWindow({ platform }: { platform: Platform }) {
  return (
    <AppWindow platform={platform} title="Sheet — Pricing" columns={2}>
      <Layers step={BUILT} />
      <PricingCanvas step={BUILT} cursor={{ x: 90, y: 90 }} />
    </AppWindow>
  )
}

export function App() {
  const detected = useMemo(detectPlatform, [])
  const [platform, setPlatform] = useState<Platform>(detected)
  return <PlatformWindow platform={platform} />
}
