import { useEffect, useRef, useState } from 'react'
import { useInView } from 'motion/react'
import source from './biplane.ts?raw'
import { t } from './i18n'
import { usePaused } from './playback'
import { DownloadIcon, Icon } from './icons'
import './scene.css'

// A raw module keeps the TypeScript intact in development as well as in a production build.
const sceneFile = `data:text/plain;charset=utf-8,${encodeURIComponent(source)}`

type Viewer = ReturnType<typeof import('./biplane').default>

export function SceneDemo() {
  const stage = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const viewer = useRef<Viewer | null>(null)
  const near = useInView(stage, { once: true, margin: '320px' })
  const [paused, setPaused] = usePaused()
  const [ready, setReady] = useState(false)

  useEffect(() => {
    const target = canvas.current
    if (!near || !target || !target.getContext('webgl2', { alpha: true, antialias: true })) return
    let cancelled = false
    import('./biplane').then(({ default: mount }) => {
      if (cancelled) return
      viewer.current = mount(target)
      setReady(true)
    }).catch(() => {
      // Keep the rendered still and the scene download if WebGL can't start.
      setReady(false)
    })
    return () => {
      cancelled = true
      viewer.current?.dispose()
      viewer.current = null
    }
  }, [near])

  return (
    <section className="scene-demo" id="three" aria-labelledby="scene-title">
      <div className="scene-intro">
        <h2 className="section-title" id="scene-title">{t('Design in 3D.')}</h2>
        <p>{t('Ask your agent for a Three.js scene. Place it next to any layer, orbit it in Live, then export editable TypeScript.')}</p>
        <a className="button primary" data-ruido="stamp" href={sceneFile} download="biplane.ts">
          <DownloadIcon /> {t('Download this scene')}
        </a>
      </div>
      <div className="scene-stage" ref={stage} data-ready={ready}>
        {!ready && <img loading="lazy" src="/art/biplane.webp" alt={t('A red toy biplane with a goggled pilot')} />}
        <canvas
          ref={canvas}
          tabIndex={ready ? 0 : -1}
          aria-hidden={!ready}
          role="group"
          aria-label={t('3D biplane. Drag or use arrow keys to orbit. Press plus and minus to zoom, Home to reset.')}
        />
        {ready && <>
          <div className="scene-tip"><Icon name="hand" />{t('Drag to orbit')}</div>
          <div className="scene-controls" role="group" aria-label={t('3D scene controls')}>
            <button data-ruido={paused ? 'propeller' : 'off'} aria-label={t(paused ? 'Spin propeller' : 'Pause propeller')} onClick={() => {
              viewer.current?.play(paused)
              setPaused(!paused)
            }}>
              {paused ? <Icon name="play" /> : <span className="pause-bars" />}
            </button>
            <button data-ruido="notch" data-ruido-pitch="-3" aria-label={t('Zoom out')} onClick={() => viewer.current?.zoom(1 / 1.15)}><Icon name="minus" /></button>
            <button data-ruido="notch" data-ruido-pitch="3" aria-label={t('Zoom in')} onClick={() => viewer.current?.zoom(1.15)}><Icon name="plus" /></button>
            <button data-ruido="snap" aria-label={t('Reset view')} onClick={() => viewer.current?.reset()}><Icon name="reset" /></button>
          </div>
        </>}
      </div>
    </section>
  )
}
