import { useEffect, useImperativeHandle, useLayoutEffect, useMemo, useReducer, useRef, useState, type Ref } from 'react'
import { needsDetail as exceedsResolution, tileSize, visibleTiles, type Camera } from './camera'
import { loadTile, type Ready, type Rect } from './session'
import { shaderPlayer } from './shaders'
import { tileCache } from './tiles'
import type { Palette } from './theme'

export type ArtworkHandle = {
  paint: (camera: Camera, interacting?: boolean) => void
}

type Props = Pick<Ready, 'page' | 'index' | 'status'> & {
  cameraRef: { current: Camera }
  width: number
  height: number
  name: string
  colors: Palette
  selected?: Rect
  handle?: Ref<ArtworkHandle>
}

const MAX_TILE_PAGES = 6

function truncateText(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string {
  if (ctx.measureText(text).width <= maxWidth) return text
  const ellipsis = '…'
  const ellipsisWidth = ctx.measureText(ellipsis).width
  if (ellipsisWidth >= maxWidth) return ''
  let lo = 0, hi = text.length
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (ctx.measureText(text.slice(0, mid)).width + ellipsisWidth <= maxWidth) lo = mid
    else hi = mid - 1
  }
  return text.slice(0, lo) + ellipsis
}

// The editor's dot grid: 24 points apart at each power-of-two zoom, travelling with the pan.
function drawDots(ctx: CanvasRenderingContext2D, { x, y, z }: Camera, cw: number, ch: number, ratio: number, color: string) {
  const pitch = 24 * z / 2 ** Math.round(Math.log2(z)) * ratio
  const size = Math.min(ratio, 2) * 1.25
  const ox = ((x * ratio) % pitch + pitch) % pitch - size / 2
  const oy = ((y * ratio) % pitch + pitch) % pitch - size / 2
  ctx.fillStyle = color
  ctx.beginPath()
  for (let dy = oy; dy < ch; dy += pitch) {
    for (let dx = ox; dx < cw; dx += pitch) ctx.rect(dx, dy, size, size)
  }
  ctx.fill()
}

// Keep the canvas backing store through edits. Only the tiles belong to a revision.
export function Artwork({ page, index, cameraRef, width, height, name, status, colors, selected, handle }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const motionCanvas = useRef<HTMLCanvasElement>(null)
  const player = useRef<ReturnType<typeof shaderPlayer>>(undefined)
  const moving = Boolean(page.motion?.length)
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null)
  const tileTimerRef = useRef<number | undefined>(undefined)
  const settleTimerRef = useRef<number | undefined>(undefined)
  const lastLevelRef = useRef<number | undefined>(undefined)
  const lastAreaKeyRef = useRef('')
  const prevIndexRef = useRef(index)
  const tileCaches = useMemo(() => new Map<number, ReturnType<typeof tileCache>>(), [page.version])
  const [retry, refresh] = useReducer(n => n + 1, 0)
  const [failed, setFailed] = useState(false)
  const [density, setDensity] = useState(window.devicePixelRatio)

  useLayoutEffect(() => {
    if (!motionCanvas.current) return
    player.current = shaderPlayer(motionCanvas.current)
    return () => { player.current?.dispose(); player.current = undefined }
  }, [moving])

  useEffect(() => {
    const media = matchMedia('(resolution: ' + density + 'dppx)')
    const change = () => setDensity(window.devicePixelRatio)
    media.addEventListener('change', change)
    return () => media.removeEventListener('change', change)
  }, [density])

  const ratio = width > 0 && height > 0
    ? Math.min(density, 4, 8192 / Math.max(width, height), Math.sqrt(10_000_000 / (width * height)))
    : 1
  const [, , w, h] = page.region
  const { width: sourceWidth, height: sourceHeight } = page.image
  const needsTiles = (scale: number) => exceedsResolution(w, h, scale, sourceWidth, sourceHeight)

  const paintRef = useRef<(cam: Camera, interacting?: boolean) => void>(() => {})

  const getTiles = (pageIndex: number) => {
    const map = tileCaches
    const hit = map.get(pageIndex)
    if (hit) {
      map.delete(pageIndex)
      map.set(pageIndex, hit)
      return hit
    }
    const created = tileCache(
      (key, signal) => loadTile(pageIndex + '/' + key, page.version, signal),
      () => {
        if (prevIndexRef.current === pageIndex) paintRef.current(cameraRef.current, false)
      },
      () => {
        if (prevIndexRef.current === pageIndex) setFailed(true)
      },
      4,
      64,
    )
    map.set(pageIndex, created)
    while (map.size > MAX_TILE_PAGES) {
      const oldest = map.entries().next()
      if (oldest.done) break
      oldest.value[1].clear()
      map.delete(oldest.value[0])
    }
    return created
  }

  if (prevIndexRef.current !== index) {
    tileCaches.get(prevIndexRef.current)?.show()
    prevIndexRef.current = index
    clearTimeout(tileTimerRef.current)
    lastAreaKeyRef.current = ''
    lastLevelRef.current = undefined
  }

  const tiles = getTiles(index)

  const syncTiles = (cam: Camera, interacting = false) => {
    if (status !== 'connected' || width <= 0 || height <= 0) {
      clearTimeout(tileTimerRef.current)
      lastAreaKeyRef.current = ''
      tiles.show()
      return
    }
    const needsDetail = needsTiles(cam.z * ratio)
    const area = visibleTiles(cam, width, height, ratio, w, h)
    if (!needsDetail || area.left >= area.right || area.top >= area.bottom) {
      clearTimeout(tileTimerRef.current)
      lastAreaKeyRef.current = ''
      tiles.show()
      return
    }
    const areaKey = index + ':' + area.level + ':' + area.left + ':' + area.top + ':' + area.right + ':' + area.bottom
    if (areaKey === lastAreaKeyRef.current && (interacting || tileTimerRef.current === undefined)) return
    lastAreaKeyRef.current = areaKey
    clearTimeout(tileTimerRef.current)
    setFailed(false)
    if (!interacting || lastLevelRef.current === area.level) {
      tileTimerRef.current = undefined
      lastLevelRef.current = area.level
      tiles.show(area)
    } else {
      // Skip intermediate pinch levels while keeping the decoded page on screen.
      tileTimerRef.current = window.setTimeout(() => {
        tileTimerRef.current = undefined
        lastLevelRef.current = area.level
        tiles.show(area)
      }, 40)
    }
  }

  const draw = (cam: Camera, interacting = false) => {
    cameraRef.current = cam
    const el = canvas.current
    if (!el || !width || !height) return
    const ctx = ctxRef.current ?? (ctxRef.current = el.getContext('2d', { alpha: false }))
    if (!ctx) return

    const cw = el.width, ch = el.height
    const bg = colors.canvas
    ctx.fillStyle = bg
    ctx.fillRect(0, 0, cw, ch)

    const { x, y, z } = cam
    drawDots(ctx, cam, cw, ch, ratio, colors.dot)
    const scale = z * ratio
    const px = Math.round(x * ratio), py = Math.round(y * ratio)
    const pw = Math.round(w * scale), ph = Math.round(h * scale)
    const { level, left, top, right, bottom } = visibleTiles(cam, width, height, ratio, w, h)
    const needsDetail = needsTiles(scale)
    const wantedCount = needsDetail && left < right && top < bottom ? (right - left) * (bottom - top) : 0

    type TileEntry = { level: number; column: number; row: number; image: ImageBitmap }
    const exactVisible: TileEntry[] = []
    let fallbackVisible: TileEntry[] | undefined
    if (needsDetail && wantedCount > 0 && tiles.images.size > 0) {
      for (const tile of tiles.images.values()) {
        if (tile.level === level && tile.column >= left && tile.column < right && tile.row >= top && tile.row < bottom) {
          exactVisible.push(tile)
        }
      }
      if (exactVisible.length < wantedCount) {
        fallbackVisible = []
        for (const tile of tiles.images.values()) {
          const span = tileSize * scale / 2 ** (tile.level / 2)
          const l = Math.round(tile.column * span), t = Math.round(tile.row * span)
          const r = Math.min(pw, Math.round((tile.column + 1) * span))
          const b = Math.min(ph, Math.round((tile.row + 1) * span))
          if (px + l >= cw || py + t >= ch || px + r <= 0 || py + b <= 0) continue
          fallbackVisible.push(tile)
        }
        if (fallbackVisible.length > 1) {
          fallbackVisible.sort((a, b) => Math.abs(b.level - level) - Math.abs(a.level - level))
        }
      }
    }

    const complete = wantedCount > 0 && exactVisible.length === wantedCount
    ctx.imageSmoothingEnabled = true
    ctx.imageSmoothingQuality = interacting ? 'low' : 'high'

    if (!complete && pw > 0 && ph > 0) {
      const clipL = Math.max(0, px), clipT = Math.max(0, py)
      const clipR = Math.min(cw, px + pw), clipB = Math.min(ch, py + ph)
      if (clipR > clipL && clipB > clipT) {
        const sx = ((clipL - px) / pw) * sourceWidth
        const sy = ((clipT - py) / ph) * sourceHeight
        const sw = ((clipR - clipL) / pw) * sourceWidth
        const sh = ((clipB - clipT) / ph) * sourceHeight
        ctx.drawImage(page.image, sx, sy, sw, sh, clipL, clipT, clipR - clipL, clipB - clipT)
      }
    }

    if (wantedCount > 0) {
      const toDraw = complete ? exactVisible : (fallbackVisible ?? [])
      for (let i = 0; i < toDraw.length; i++) {
        const tile = toDraw[i]
        const span = tileSize * scale / 2 ** (tile.level / 2)
        const l = Math.round(tile.column * span), t = Math.round(tile.row * span)
        const r = Math.min(pw, Math.round((tile.column + 1) * span))
        const b = Math.min(ph, Math.round((tile.row + 1) * span))
        if (px + l >= cw || py + t >= ch || px + r <= 0 || py + b <= 0) continue
        if (!complete) {
          ctx.fillStyle = bg
          ctx.fillRect(px + l, py + t, r - l, b - t)
        }
        ctx.drawImage(tile.image, px + l, py + t, r - l, b - t)
      }
    }

    // Draw layer captions directly on canvas: zero DOM layout thrashing during pan/zoom.
    if (page.layers.length > 0) {
      const compact = z < 0.25
      const fontSize = (compact ? 9 : 11) * ratio
      const offsetY = (compact ? 4 : 6) * ratio
      ctx.font = '400 ' + fontSize + 'px Geist, "SF Pro Text", "Helvetica Neue", sans-serif'
      ctx.fillStyle = colors.muted
      ctx.textBaseline = 'bottom'
      const pad = 4 * ratio
      for (let i = 0; i < page.layers.length; i++) {
        const [label, [lx, ly, lw]] = page.layers[i]
        const cssPixels = lw * z
        if (cssPixels < 42) continue
        const tx = px + lx * scale + pad
        const ty = py + ly * scale - offsetY
        const maxW = (cssPixels - 8) * ratio
        if (tx + maxW < 0 || tx > cw || ty < 0 || ty - fontSize > ch) continue
        const text = truncateText(ctx, label, maxW)
        if (text) ctx.fillText(text, tx, ty)
      }
    }

    if (selected) {
      const ox = px + selected[0] * scale
      const oy = py + selected[1] * scale
      const ow = selected[2] * scale
      const oh = selected[3] * scale
      if (ox + ow >= -4 && ox <= cw + 4 && oy + oh >= -4 && oy <= ch + 4) {
        ctx.strokeStyle = colors.selection
        ctx.lineWidth = 1.5 * ratio
        ctx.strokeRect(ox, oy, ow, oh)
      }
    }

    player.current?.show({ page, camera: cam, width, height, ratio })
    syncTiles(cam, interacting)
    clearTimeout(settleTimerRef.current)
    if (interacting) {
      settleTimerRef.current = window.setTimeout(() => paintRef.current(cameraRef.current, false), 120)
    }
  }

  paintRef.current = draw

  useImperativeHandle(handle, () => ({
    paint: (cam, interacting = false) => paintRef.current(cam, interacting),
  }))

  useLayoutEffect(() => () => {
    clearTimeout(tileTimerRef.current)
    clearTimeout(settleTimerRef.current)
    lastAreaKeyRef.current = ''
    lastLevelRef.current = undefined
    for (const cache of tileCaches.values()) cache.clear()
    tileCaches.clear()
  }, [tileCaches])

  useEffect(() => {
    setFailed(false)
    lastAreaKeyRef.current = ''
    syncTiles(cameraRef.current)
  }, [retry, status, index, page.version])

  useLayoutEffect(() => {
    draw(cameraRef.current, false)
  }, [page, index, width, height, ratio, colors, selected])

  return <>
    <canvas className="art" ref={canvas} aria-label={name} width={Math.round(width * ratio)} height={Math.round(height * ratio)} />
    {moving && <canvas className="art" ref={motionCanvas} aria-hidden="true" />}
    {failed && <button className="connection" onClick={refresh} onPointerDown={e => e.stopPropagation()}>Retry loading detail</button>}
  </>
}
