import { useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react'
import { tileSize, visibleTiles, type Camera } from './camera'
import { loadTile, type Ready } from './session'
import { tileCache } from './tiles'

type Props = Pick<Ready, 'page' | 'index' | 'status'> & { camera: Camera; width: number; height: number; name: string }

// Artwork is keyed by page and version so saved edits never reuse stale tiles.
export function Artwork({ page, index, camera, width, height, name, status }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [generation, redraw] = useReducer(n => n + 1, 0)
  const [retry, refresh] = useReducer(n => n + 1, 0)
  const [failed, setFailed] = useState(false)
  const [tiles] = useState(() => tileCache(
    (key, signal) => loadTile(index + '/' + key, page.version, signal),
    redraw, () => setFailed(true),
  ))
  const [density, setDensity] = useState(window.devicePixelRatio)
  useEffect(() => {
    const media = matchMedia('(resolution: ' + density + 'dppx)')
    const change = () => setDensity(window.devicePixelRatio)
    media.addEventListener('change', change)
    return () => media.removeEventListener('change', change)
  }, [density])
  const ratio = Math.min(density, 4, 8192 / Math.max(width, height), Math.sqrt(10_000_000 / (width * height)))
  const [, , w, h] = page.region
  const { x, y, z } = camera
  const { level, left, top, right, bottom } = visibleTiles(camera, width, height, ratio, w, h)
  const needsDetail = width > 0 && height > 0 &&
    (w * z * ratio > page.image.naturalWidth || h * z * ratio > page.image.naturalHeight)

  useEffect(() => tiles.clear, [tiles])
  useEffect(() => {
    setFailed(false)
    if (status !== 'connected' || !needsDetail || left >= right || top >= bottom) {
      tiles.show()
      return
    }
    // Skip intermediate pinch levels. Keep the decoded page on screen
    // while deep zooms refine silently in the background.
    const timer = window.setTimeout(() => tiles.show({ level, left, top, right, bottom }), 75)
    return () => clearTimeout(timer)
  }, [tiles, needsDetail, level, left, top, right, bottom, retry, status])

  useLayoutEffect(() => {
    const ctx = canvas.current?.getContext('2d')
    if (!ctx || !width || !height) return
    const scale = z * ratio
    const px = Math.round(x * ratio), py = Math.round(y * ratio)
    const pw = Math.round(w * scale), ph = Math.round(h * scale)
    ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height)
    ctx.imageSmoothingQuality = 'high'
    const cached = Array.from(tiles.images.values())
    const visible = cached.filter(tile => tile.level === level && tile.column >= left && tile.column < right && tile.row >= top && tile.row < bottom)
    const complete = needsDetail && visible.length === (right - left) * (bottom - top)
    if (!complete) ctx.drawImage(page.image, px, py, pw, ph)
    if (!needsDetail || left >= right || top >= bottom) return
    // Paint the closest resolution last. Round shared edges once in physical
    // pixels and replace the preview under transparent artwork.
    const draw = complete ? visible : cached.sort((a, b) => Math.abs(b.level - level) - Math.abs(a.level - level))
    for (const tile of draw) {
      const span = tileSize * scale / 2 ** (tile.level / 2)
      const l = Math.round(tile.column * span), t = Math.round(tile.row * span)
      const r = Math.min(pw, Math.round((tile.column + 1) * span))
      const b = Math.min(ph, Math.round((tile.row + 1) * span))
      if (px + l >= ctx.canvas.width || py + t >= ctx.canvas.height || px + r <= 0 || py + b <= 0) continue
      if (!complete) ctx.clearRect(px + l, py + t, r - l, b - t)
      ctx.drawImage(tile.image, px + l, py + t, r - l, b - t)
    }
  }, [generation, tiles, page, width, height, x, y, z, ratio, level, needsDetail, w, h, left, right, top, bottom])
  return <>
    <canvas className="art" ref={canvas} aria-label={name} width={Math.round(width * ratio)} height={Math.round(height * ratio)} />
    {failed && <button className="connection" onClick={refresh} onPointerDown={e => e.stopPropagation()}>Retry loading detail</button>}
  </>
}
