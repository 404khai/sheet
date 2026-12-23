type Bounds = Pick<DOMRect, 'left' | 'top' | 'right' | 'bottom'>
type Styles = Record<string, string>
type Parent = number | null

interface Layer {
  parent: Parent
  x: number
  y: number
  width: number
  height: number
  name: string
  styles: Styles
  text?: string
  raster: boolean
}

interface Snapshot {
  width: number
  height: number
  scrollX: number
  scrollY: number
  name: string
  layers: Layer[]
  png?: string
}

interface Window {
  restoreSheetText?: () => void
  restoreSheetPage?: () => void
  showSheetTile?: (top: number) => Promise<void>
}

// Walk the page once so lazy content loads and scroll reveals play, then hold it still for measuring.
// Everything is undone by restoreSheetPage, or by a timer if the popup closes midway.
async function preparePage(maxHeight: number) {
  window.restoreSheetPage?.()
  const { scrollX, scrollY } = window
  const marker = `data-sheet-capture-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`
  const marked = new Set<Element>()
  const roots = new Set<Document | ShadowRoot>()
  const sheet = new CSSStyleSheet()
  // Sticky boxes with no inset stay in flow. Fixed boxes belong to the first screen only.
  sheet.replaceSync(`
    html, body { scroll-snap-type: none !important }
    [${marker}=sticky] { inset: auto !important; transition: none !important }
    [${marker}=fixed] { opacity: 0 !important; transition: none !important }`)
  const pause = (ms: number) => new Promise(resolve => setTimeout(resolve, ms))
  const frames = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  const go = (left: number, top: number) => window.scrollTo({ left, top, behavior: 'instant' })
  const pageHeight = () => document.documentElement.scrollHeight
  const parentOf = (el: Element) => el.assignedSlot || el.parentElement || (el.getRootNode() as ShadowRoot).host
  function pinnedToViewport(el: Element, position: string) {
    for (let up = parentOf(el); up; up = parentOf(up)) {
      const s = getComputedStyle(up)
      const root = up === document.body || up === document.documentElement
      if (position === 'sticky' ? !root && /auto|scroll|hidden/.test(s.overflow)
        : s.transform !== 'none' || s.filter !== 'none' || s.perspective !== 'none' || /layout|paint|strict|content/.test(s.contain)) return false
    }
    return true
  }
  function pin(position: 'sticky' | 'fixed', root: Document | ShadowRoot = document) {
    if (!roots.has(root)) {
      roots.add(root)
      root.adoptedStyleSheets.push(sheet)
    }
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot) pin(position, el.shadowRoot)
      if (getComputedStyle(el).position === position && !marked.has(el) && pinnedToViewport(el, position)) {
        marked.add(el)
        el.setAttribute(marker, position)
      }
    }
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  let stopped = false
  const keepAlive = () => {
    clearTimeout(timer)
    if (stopped) return
    timer = setTimeout(() => window.restoreSheetPage?.(), 8000)
  }
  window.restoreSheetPage = () => {
    stopped = true
    clearTimeout(timer)
    window.restoreSheetText?.()
    for (const el of marked) el.removeAttribute(marker)
    for (const root of roots) root.adoptedStyleSheets = root.adoptedStyleSheets.filter(s => s !== sheet)
    go(scrollX, scrollY)
    delete window.restoreSheetPage
    delete window.showSheetTile
  }
  window.showSheetTile = async top => {
    keepAlive()
    go(0, top)
    await frames()
    if (top > 0) {
      pin('fixed')
      await frames()
    }
  }
  keepAlive()
  // Follow sections that mount late, but do not chase an endless feed.
  const end = Math.min(maxHeight, pageHeight() + 10 * innerHeight)
  for (let top = 0; top < Math.min(end, pageHeight()); top += innerHeight) {
    keepAlive()
    go(0, top)
    await pause(120)
    if (stopped) return
  }
  go(0, 0)
  keepAlive()
  pin('sticky')
  const loading = [...document.images].filter(image => !image.complete)
  const settling = document.getAnimations().filter(a => a.playState === 'running' && a.effect?.getComputedTiming().endTime !== Infinity)
  await Promise.race([
    Promise.allSettled([...loading.map(image => image.decode()), ...settling.map(a => a.finished)]),
    pause(3000),
  ])
  await pause(300)
  // Freeze what still moves, such as logo marquees, so image crops match the measured boxes.
  sheet.insertRule('*, ::before, ::after { animation-play-state: paused !important }')
  keepAlive()
}

// A fixed background is placed against the screen, so a full-page screenshot leaves it blank further
// down. Redraw each as it looks with its element on screen. Only for the agent's disposable browser,
// as nothing restores this; the extension scrolls to each image instead.
async function placeFixedBackgrounds() {
  const root = document.documentElement
  // One wait for every image together, so slow ones cannot use up the capture.
  const deadline = new Promise(resolve => setTimeout(resolve, 1500))
  await Promise.all([...document.querySelectorAll<HTMLElement>('body *')].map(async el => {
    const s = getComputedStyle(el)
    if (!s.backgroundAttachment.includes('fixed') || !s.backgroundImage.includes('url(')) return
    const shown = el.getBoundingClientRect()
    // Unseen elements, including those under a transparent one, are not measured.
    if (!shown.width || !shown.height || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return
    const { backgroundImage, backgroundSize: fit, backgroundPosition } = s
    // Several layers or other sizing keep their own values, measured against the element.
    const url = /^url\("(.*)"\)$/.exec(backgroundImage)?.[1]
    const position = backgroundPosition.split(' ')
    if (!url || (fit !== 'cover' && fit !== 'contain') || position.length !== 2) {
      // Those already on the first screen show as they are.
      if (shown.top + scrollY >= innerHeight) el.style.setProperty('background-attachment', 'scroll', 'important')
      return
    }
    const image = new Image()
    image.src = url
    await Promise.race([image.decode().catch(() => {}), deadline])
    if (!image.naturalWidth || !image.naturalHeight) return
    const scale = (fit === 'cover' ? Math.max : Math.min)(root.clientWidth / image.naturalWidth, innerHeight / image.naturalHeight)
    const size = [image.naturalWidth * scale, image.naturalHeight * scale]
    const box = el.getBoundingClientRect()
    const top = box.top + scrollY
    // Anything on the first screen as it loads; lower down as it looks scrolled to the middle.
    const scroll = top < innerHeight ? 0
      : Math.max(0, Math.min(root.scrollHeight - innerHeight, top - (innerHeight - box.height) / 2))
    const corner = [box.left + el.clientLeft, top - scroll + el.clientTop]
    const offset = [root.clientWidth, innerHeight].map((screen, axis) => {
      const value = parseFloat(position[axis]!)
      return (position[axis]!.endsWith('%') ? (screen - size[axis]!) * value / 100 : value) - corner[axis]!
    })
    el.style.setProperty('background-attachment', 'scroll', 'important')
    // Fixed backgrounds ignore the origin; scrolling ones measure from it.
    el.style.setProperty('background-origin', 'padding-box', 'important')
    el.style.setProperty('background-size', `${size[0]}px ${size[1]}px`, 'important')
    el.style.setProperty('background-position', `${offset[0]}px ${offset[1]}px`, 'important')
  }))
}

// Runs in an isolated world, both via activeTab and the agent's temporary Chrome profile.
async function measurePage(fullPage = false, preparePixels = false, maxArea = 16000000, maxHeight = 16000): Promise<Snapshot | { error: string }> {
  window.restoreSheetText?.()
  await Promise.race([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 1500))])
  const width = innerWidth
  const height = fullPage ? Math.max(innerHeight, document.documentElement.scrollHeight) : innerHeight
  const { scrollX, scrollY } = window
  if (width * height > maxArea || height > maxHeight) return { error: 'Page too large. Try a smaller viewport.' }
  const layers: Layer[] = []
  const images: DOMRect[] = []
  const editable: { rect: DOMRect; source: Range | HTMLInputElement; styles: Styles }[] = []
  const viewport = new DOMRect(0, 0, width, height)
  let viewportParent: Parent = null
  const roots: (Document | ShadowRoot)[] = [document]
  // When the root is transparent Chrome propagates the body background to the viewport.
  const rootStyle = getComputedStyle(document.documentElement)
  const bodyPaint = document.body && rootStyle.backgroundColor === 'rgba(0, 0, 0, 0)' &&
    rootStyle.backgroundImage === 'none' && getComputedStyle(document.body).backgroundColor
  const range = document.createRange()
  const intersects = (a: Bounds, b: Bounds) => a.right > b.left && a.bottom > b.top && a.left < b.right && a.top < b.bottom
  const overlap = (a: Bounds, b: Bounds): Bounds => ({
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom),
  })
  const transparent = 'rgba(0, 0, 0, 0)'
  const label = (value: string, length: number) => value.slice(0, length).replace(/[\uD800-\uDBFF]$/, '')
  if (bodyPaint && bodyPaint !== transparent) {
    add(null, new DOMRect(0, 0, width, height), 'Page background', { 'background-color': bodyPaint })
  }
  const font = ['font-family', 'font-weight', 'font-style', 'font-size', 'letter-spacing', 'color',
    'text-transform', 'text-decoration-line', 'text-shadow', 'direction']
  const textStyle = (s: CSSStyleDeclaration): Styles => Object.fromEntries(font.map(key => [key, s.getPropertyValue(key)]))
  function add(parent: Parent, rect: DOMRect, name: string, styles: Styles, content?: 'raster' | { text: string; source: Range | HTMLInputElement }) {
    if (layers.length >= 6000) throw Error('Over 6,000 layers. Try a smaller viewport.')
    const { x, y, width, height } = rect
    const raster = content === 'raster'
    const text = raster ? undefined : content?.text
    if (preparePixels && content) {
      if (raster) images.push(rect)
      else {
        const source = content.source
        editable.push({ rect, source: source instanceof Range ? source.cloneRange() : source, styles })
      }
    }
    return layers.push({ parent, x, y, width, height, name: label(name, 80), styles, text, raster }) - 1
  }
  // How far transforms stretch a box. Undefined when it is rotated, skewed, mirrored or in 3D.
  function scaleOf(el: Element) {
    let x = 1, y = 1
    for (let up: Element | null | undefined = el; up; up = up.assignedSlot || up.parentElement || (up.getRootNode() as ShadowRoot).host) {
      const { transform, scale, rotate } = getComputedStyle(up)
      const m = new DOMMatrix(transform)
      const [sx = 1, sy = sx, sz = 1] = scale === 'none' ? [] : scale.split(' ').map(Number)
      if (!m.is2D || m.b || m.c || rotate !== 'none' || sz !== 1) return
      x *= m.a * sx
      y *= m.d * sy
    }
    return x > 0 && y > 0 ? { x, y } : undefined
  }
  // What `clip-path: inset()` or the older `clip: rect()` leaves of a box. Both can hide it entirely.
  // Undefined when nothing is clipped, or when the shape is not one we can measure.
  function clippedArea(el: Element, s: CSSStyleDeclaration, r: DOMRect): Bounds | undefined {
    const nothing = { left: r.left, top: r.top, right: r.left, bottom: r.top }
    if (/^circle\(0(?:px|%)?[ )]/.test(s.clipPath)) return nothing
    // A trailing reference box, such as margin-box, does not match.
    const inset = /^inset\(([^()]+)\)$/.exec(s.clipPath)?.[1]
    const rect = ['absolute', 'fixed'].includes(s.position) && /^rect\((.+)\)$/.exec(s.clip)?.[1]
    if (!inset && !rect) return
    // Offsets are in the element's own pixels, but `r` is measured after transforms.
    const scale = scaleOf(el)
    const width = scale ? r.width / scale.x : el instanceof HTMLElement ? el.offsetWidth : r.width
    const height = scale ? r.height / scale.y : el instanceof HTMLElement ? el.offsetHeight : r.height
    let left, top, right, bottom
    if (inset) {
      const sides = inset.split(' round ')[0]!.trim().split(/\s+/)
      const px = (value: string, size: number) => parseFloat(value) * (value.endsWith('%') ? size / 100 : 1)
      const [t = '0', e = t, b = t, l = e] = sides
      left = px(l, width)
      top = px(t, height)
      right = width - px(e, width)
      bottom = height - px(b, height)
    } else {
      const [t, e, b, l] = (rect as string).split(/[,\s]+/).map(parseFloat)
      const or = (value: number | undefined, auto: number) => value == null || Number.isNaN(value) ? auto : value
      left = or(l, 0)
      top = or(t, 0)
      right = or(e, width)
      bottom = or(b, height)
    }
    if (left >= right || top >= bottom) return nothing
    return scale && {
      left: r.left + left * scale.x,
      top: r.top + top * scale.y,
      right: r.left + right * scale.x,
      bottom: r.top + bottom * scale.y,
    }
  }
  // Split only wrapped runs. Binary search for each line break instead of measuring every glyph.
  function lines(node: Text, style: CSSStyleDeclaration, parent: Parent, clip: Bounds) {
    if (!node.data.trim()) return
    const end = node.length
    range.selectNodeContents(node)
    if (!intersects(range.getBoundingClientRect(), clip)) return
    if (end > 65536) throw Error('Text run too long. Try a different page.')
    const preserve = ['pre', 'pre-wrap', 'break-spaces'].includes(style.whiteSpace)
    const value = node.data
    const rects = range.getClientRects()
    for (let start = 0; start < end;) {
      range.setStart(node, start)
      range.setEnd(node, start + 1)
      const first = range.getBoundingClientRect()
      if (first.top >= clip.bottom && style.writingMode === 'horizontal-tb' && style.transform === 'none') break
      let lo = start + 1, hi = end
      if (rects.length > 1) {
        while (lo < hi) {
          const mid = Math.ceil((lo + hi) / 2)
          range.setStart(node, mid - 1)
          range.setEnd(node, mid)
          if (range.getBoundingClientRect().top > first.top + first.height / 2) hi = mid - 1
          else lo = mid
        }
      } else lo = end
      range.setStart(node, start)
      range.setEnd(node, lo)
      let text = value.slice(start, lo)
      start = lo
      if (!text.trim()) continue
      // Anchor the first painted glyph. Leading whitespace can collapse at a wrap.
      if (!preserve) {
        text = text.trimStart()
        range.setStart(node, lo - text.length)
        text = text.trimEnd()
        range.setEnd(node, range.startOffset + text.length)
        text = text.replace(/[ \t\r\n]+/g, ' ')
      } else text = text.replace(/[\r\n]+$/, '')
      const rect = range.getBoundingClientRect()
      if (!rect.width || !rect.height || !intersects(rect, clip)) continue
      const styles = textStyle(style)
      styles['line-height'] = rect.height + 'px'
      styles['white-space'] = 'pre'
      add(parent, rect, label(text.trim(), 60), styles, { text, source: range })
    }
  }
  // `shape` is what clip-path leaves. Unlike overflow, it also applies to fixed descendants.
  function visit(el: Element, parent: Parent, clip: Bounds, shape: Bounds, depth: number, fixedToViewport: boolean) {
    const s = getComputedStyle(el)
    if (s.display === 'none' || s.opacity === '0' || s.contentVisibility === 'hidden') return
    if (s.display !== 'contents' && !el.checkVisibility()) return
    if (depth > 100) throw Error('This page is nested too deeply.')
    const r = el.getBoundingClientRect()
    if (s.position === 'fixed' && fixedToViewport) {
      parent = viewportParent
      clip = shape
    }
    const area = s.display !== 'contents' && clippedArea(el, s, r)
    if (area) {
      shape = overlap(area, shape)
      clip = overlap(area, clip)
      if (clip.left >= clip.right || clip.top >= clip.bottom) return
    }
    const visible = s.visibility === 'visible' && r.width > 0 && r.height > 0 && intersects(r, clip)
    // Viewport overflow propagates from body. An absolute app shell can leave both roots 0px tall.
    const box = el !== document.documentElement && el !== document.body && s.display !== 'contents'
    const clipX = box && s.overflowX !== 'visible'
    const clipY = box && s.overflowY !== 'visible'
    if (clipX || clipY) {
      clip = {
        left: clipX ? Math.max(r.left, clip.left) : clip.left,
        top: clipY ? Math.max(r.top, clip.top) : clip.top,
        right: clipX ? Math.min(r.right, clip.right) : clip.right,
        bottom: clipY ? Math.min(r.bottom, clip.bottom) : clip.bottom,
      }
      if (clip.left >= clip.right || clip.top >= clip.bottom) return
    }
    const tag = el.localName
    const field = ['input', 'textarea', 'select'].includes(tag) || (el instanceof HTMLElement && el.isContentEditable)
    if (visible) {
      const styles: Styles = {}
      const name = el.getAttribute('aria-label') || el.id || tag
      const media = ['svg', 'img', 'canvas', 'video', 'iframe', 'object', 'embed'].includes(tag)
      const leaf = !field && !el.shadowRoot && !el.childElementCount &&
        (!el.textContent?.trim() || parseFloat(s.textIndent) <= -r.width)
      const generated = leaf && ['::before', '::after'].some(p => !['none', 'normal'].includes(getComputedStyle(el, p).content))
      const gradient = /^(?:(?:repeating-)?(?:linear|radial)|conic)-gradient\(/.test(s.backgroundImage) && !s.backgroundImage.includes('url(')
      const bitmap = media || generated || (leaf && (s.maskImage !== 'none' || (!gradient && s.backgroundImage !== 'none')))
      if (s.zIndex !== 'auto') styles['z-index'] = s.zIndex
      else if (s.position === 'fixed' || s.position === 'sticky') styles['z-index'] = '1'
      if (bitmap) {
        const x = Math.max(r.left, clip.left)
        const y = Math.max(r.top, clip.top)
        add(parent, new DOMRect(x, y, Math.min(r.right, clip.right) - x, Math.min(r.bottom, clip.bottom) - y), name, styles, 'raster')
        return
      }
      if (s.backgroundColor !== transparent && !(el === document.body && bodyPaint)) styles['background-color'] = s.backgroundColor
      if (gradient) styles['background-image'] = s.backgroundImage
      if (s.opacity !== '1') styles.opacity = s.opacity
      if (s.boxShadow !== 'none') styles['box-shadow'] = s.boxShadow
      if (clipX && clipY) styles.overflow = 'hidden'
      else if (clipX) styles['overflow-x'] = 'hidden'
      else if (clipY) styles['overflow-y'] = 'hidden'
      for (const corner of ['top-left', 'top-right', 'bottom-left', 'bottom-right']) {
        const key = 'border-' + corner + '-radius'
        if (s.getPropertyValue(key) !== '0px') styles[key] = s.getPropertyValue(key)
      }
      for (const side of ['top', 'right', 'bottom', 'left']) {
        const key = 'border-' + side
        if (s.getPropertyValue(key + '-width') !== '0px') {
          for (const attr of ['width', 'color', 'style']) styles[key + '-' + attr] = s.getPropertyValue(key + '-' + attr)
        }
      }
      // A submit control's static caption is its rendered label. Never read live input values.
      if (el instanceof HTMLInputElement && ['submit', 'button', 'reset'].includes(el.type)) {
        const caption = el.getAttribute('value')
        if (caption) {
          Object.assign(styles, textStyle(s), { 'text-align': 'center', 'white-space': 'pre',
            'line-height': Math.max(1, r.height - parseFloat(s.borderTopWidth) - parseFloat(s.borderBottomWidth)) + 'px' })
          add(parent, r, caption, styles, { text: caption, source: el })
          return
        }
      }
      if (el instanceof HTMLInputElement && el.matches(':placeholder-shown') && el.placeholder.trim()) {
        const inset = parseFloat(s.paddingLeft) + parseFloat(s.borderLeftWidth)
        const placeholder = getComputedStyle(el, '::placeholder')
        const input = add(parent, r, name, styles)
        const area = new DOMRect(r.left + inset, r.top, Math.max(1, r.width - inset), r.height)
        add(input, area, 'Placeholder', { ...textStyle(placeholder), 'line-height': r.height + 'px', 'white-space': 'pre' }, { text: el.placeholder, source: el })
        return
      }
      if (Object.keys(styles).length || el.childElementCount > 1 || ['header', 'main', 'section', 'article', 'nav', 'footer', 'button'].includes(tag)) {
        parent = add(parent, r, name, styles)
      }
    }
    // Skip fields, editable content and their descendants.
    if (field || el instanceof SVGSVGElement) return
    if (el.shadowRoot) roots.push(el.shadowRoot)
    if (el === document.body || el === document.documentElement) viewportParent = parent
    const childFixed = fixedToViewport && s.transform === 'none' && s.filter === 'none' &&
      s.perspective === 'none' && !/layout|paint|strict|content/.test(s.contain)
    const children = el instanceof HTMLSlotElement ? el.assignedNodes({ flatten: true }) : (el.shadowRoot || el).childNodes
    for (const child of children) {
      if (child instanceof Element) visit(child, parent, clip, shape, depth + 1, childFixed)
      else if (child instanceof Text && s.visibility === 'visible') lines(child, s, parent, clip)
    }
  }
  try {
    visit(document.documentElement, null, viewport, viewport, 0, true)
    if (!layers.length) return { error: 'No visible layers found. Let the page load and try again.' }
    const overlaps = editable.filter(({ rect }) => images.some(image => intersects(rect, image)))
    if (overlaps.length) {
      const name = `sheet-capture-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`
      const marker = `data-${name}`
      const ranges = new Highlight()
      const marked = new Set<Element>()
      for (const { source, styles } of overlaps) {
        if (source instanceof HTMLInputElement) {
          marked.add(source)
        } else {
          ranges.add(source)
          const owner = source.startContainer.parentElement
          if (owner && (styles['text-shadow'] !== 'none' || styles['text-decoration-line'] !== 'none')) marked.add(owner)
        }
      }
      const mask = new CSSStyleSheet()
      mask.replaceSync(`
        ::highlight(${name}) { color: transparent !important }
        ::highlight(${name}), input[${marker}], input[${marker}]::placeholder {
          -webkit-text-fill-color: transparent !important; -webkit-text-stroke-color: transparent !important;
        }
        [${marker}], input[${marker}]::placeholder {
          text-shadow: none !important; text-decoration-color: transparent !important;
        }`)
      const restore = () => {
        clearTimeout(timer)
        CSS.highlights.delete(name)
        for (const el of marked) el.removeAttribute(marker)
        for (const root of roots) {
          const at = root.adoptedStyleSheets.indexOf(mask)
          if (at >= 0) root.adoptedStyleSheets.splice(at, 1)
        }
        delete window.restoreSheetText
      }
      const timer = window.restoreSheetPage ? undefined : setTimeout(restore, 1500)
      window.restoreSheetText = restore
      CSS.highlights.set(name, ranges)
      for (const el of marked) el.setAttribute(marker, '')
      for (const root of roots) root.adoptedStyleSheets.push(mask)
      await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 80))))
    }
    return { width, height, scrollX, scrollY, name: label(document.title, 120) || location.hostname, layers }
  } catch (error) {
    window.restoreSheetText?.()
    return { error: error instanceof Error ? error.message : 'Could not measure the page.' }
  }
}
