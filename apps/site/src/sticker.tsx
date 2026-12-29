import { motion, useMotionValue, useReducedMotion, useTransform, type MotionStyle } from 'motion/react'
import { useRef, type ReactNode } from 'react'
import { playSound } from './sounds'
import './sticker.css'

export function Sticker({ name, children, style }: { name: 'pointer' | 'chat' | 'plane' | 'star' | 'heart' | 'inspector' | 'questions'; children?: ReactNode; style?: MotionStyle }) {
  const reduce = useReducedMotion()
  return (
    <motion.span
      className={`sticker sticker-${name}`}
      style={style}
      aria-hidden="true"
      drag={!reduce}
      onDragStart={() => playSound('lift')}
      onDragEnd={() => playSound('snap')}
      dragConstraints={{ left: -128, right: 128, top: -96, bottom: 96 }}
      dragElastic={0.08}
      dragSnapToOrigin
      dragMomentum={false}
      dragTransition={{ bounceStiffness: 465, bounceDamping: 30 }}
      whileDrag={{ rotate: name === 'pointer' ? 12 : -12, scale: 1.12 }}
      transition={{ type: 'spring', stiffness: 530, damping: 30 }}
    >
      <span className="sticker-art">
        <img src={`/art/stickers/${name}.webp`} draggable={false} loading={name === 'pointer' || name === 'chat' ? 'eager' : 'lazy'} alt="" />
        {children}
      </span>
    </motion.span>
  )
}

export function PaperPlane() {
  const path = useRef<SVGSVGElement>(null)
  const reduce = useReducedMotion()
  const x = useMotionValue(0)
  const y = useMotionValue(0)
  const trail = useTransform(() => {
    const scale = 400 / (path.current?.clientWidth || 400)
    const dx = x.get() * scale
    const dy = y.get() * scale
    return `M2 65 C104 83 151 116 201 97 C294 62 228 -24 199 30 C158 106 ${304 + dx * .6} ${114 + dy} ${370 + dx} ${65 + dy}`
  })
  return (
    <div className="flight" aria-hidden="true">
      <motion.svg
        ref={path}
        viewBox="0 0 400 130"
        fill="none"
        initial={reduce ? false : { opacity: 0, clipPath: 'inset(-100% 100% -100% 0)' }}
        whileInView={{ opacity: 1, clipPath: 'inset(-200% -200% -200% -200%)' }}
        viewport={{ once: true }}
        transition={{ duration: .85, ease: 'easeOut' }}
      >
        <motion.path d={trail} stroke="currentColor" strokeDasharray="5 8" strokeLinecap="round" />
      </motion.svg>
      <Sticker name="plane" style={{ x, y }} />
    </div>
  )
}
