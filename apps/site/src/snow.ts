const ledge = 16
const step = 4

function snowBank(button: HTMLElement) {
  const cap = document.createElement('canvas')
  const context = cap.getContext('2d')
  if (!context) return
  const width = Math.max(80, button.offsetWidth - 4)
  cap.width = width * 2
  cap.height = 44
  cap.className = 'snow-cap'
  cap.setAttribute('aria-hidden', 'true')
  button.append(cap)
  context.scale(2, 2)

  const count = Math.ceil(width / step)
  const phase = Math.random() * Math.PI * 2
  const powder = Array.from({ length: count + 1 }, (_, i) =>
    2.5 + Math.cos(i * .45 + phase) + Math.random() * 2)
  const limit = powder.map((depth, i) => depth + 6 + Math.sin(i * .28 + phase) * 2.5)
  const shade = context.createLinearGradient(0, ledge - 8, 0, ledge + 5)
  shade.addColorStop(0, '#fff')
  shade.addColorStop(.58, '#edf7ff')
  shade.addColorStop(.77, '#d6eafb')
  shade.addColorStop(1, '#92b5da')

  const paint = () => {
    context.clearRect(0, 0, width, 22)
    context.beginPath()
    context.moveTo(0, ledge + 2)
    for (let i = 1; i < count; i++) {
      const x = i * width / count
      const rise = Math.min(powder[i], x, width - x)
      context.quadraticCurveTo(x - step / 2, ledge - rise, x + step / 2, ledge - rise)
    }
    context.quadraticCurveTo(width, ledge - 1, width, ledge + 2)
    for (let i = count - 1; i > 0; i--) {
      const x = i * width / count
      const lip = 2.5 + Math.sin(i * .64 + phase) * 1.35 + Math.cos(i * 1.5)
      context.quadraticCurveTo(x, ledge + lip, x - step / 2, ledge + lip)
    }
    context.closePath()
    context.fillStyle = shade
    context.fill()
  }

  paint()
  function catchFlake(fraction: number, y: number, radius: number) {
    const index = Math.round(fraction * count)
    if (y + radius < ledge - powder[index] || y > ledge + 1) return false
    for (let i = Math.max(0, index - 2); i <= Math.min(count, index + 2); i++) {
      const amount = radius * (1 - Math.abs(i - index) / 3)
      powder[i] = Math.min(limit[i], powder[i] + amount)
    }
    paint()
    return true
  }
  return { cap, catchFlake }
}

export function makeDrifts() {
  const buttons = document.querySelectorAll<HTMLElement>('.small-download, main .button, .edit-print, .agent-picker, .button-source .copy-button')
  return Array.from(buttons, snowBank).filter((bank) => bank !== undefined)
}

function flakeSprite() {
  const image = document.createElement('canvas')
  image.width = image.height = 32
  const ctx = image.getContext('2d')
  if (!ctx) return image
  const light = ctx.createRadialGradient(15, 12, 0, 16, 16, 16)
  light.addColorStop(0, 'white')
  light.addColorStop(.4, '#ffffffef')
  light.addColorStop(.64, '#dbeeffad')
  light.addColorStop(1, '#a3cfef00')
  ctx.fillStyle = light
  ctx.fillRect(0, 0, 32, 32)
  return image
}

export function snowfall(canvas: HTMLCanvasElement, drifts: ReturnType<typeof makeDrifts>) {
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  const image = flakeSprite()
  const demo = document.getElementById('demo')
  const closing = document.getElementById('download')
  let width = 0
  let height = 0
  let last = performance.now()
  let frame = 0
  let flakes: { x: number; y: number; depth: number; phase: number }[] = []

  const resize = () => {
    const scale = Math.min(window.devicePixelRatio, 1.5)
    width = canvas.clientWidth
    height = canvas.clientHeight
    canvas.width = Math.round(width * scale)
    canvas.height = Math.round(height * scale)
    ctx.setTransform(scale, 0, 0, scale, 0, 0)
    flakes = Array.from({ length: Math.min(320, Math.ceil(width * height / 4800)) }, () => ({
      x: Math.random() * width,
      y: Math.random() * height,
      depth: Math.random(),
      phase: Math.random() * Math.PI * 2,
    }))
  }

  const draw = (now: number) => {
    const dt = Math.min((now - last) / 1000, .05)
    last = now
    const time = now / 1000
    const wind = 10 * Math.sin(time * .48)
    const demoTop = demo?.getBoundingClientRect().top ?? height
    const closingTop = closing?.getBoundingClientRect().top ?? height
    const banks = drifts.map(({ cap, catchFlake }) => ({ rect: cap.getBoundingClientRect(), catchFlake }))
      .filter(({ rect }) => rect.width && rect.bottom > 0 && rect.top < height)
    ctx.clearRect(0, 0, width, height)
    for (const flake of flakes) {
      const { depth, phase } = flake
      const radius = 1.4 + depth ** 3 * 4
      flake.x += dt * (wind + 18 * Math.sin(time * (1 + depth) + phase))
      flake.y += dt * (32 + depth * 68)
      if (flake.x < -radius) flake.x = width + radius
      if (flake.x > width + radius) flake.x = -radius
      const landed = banks.some(({ rect, catchFlake }) =>
        flake.x >= rect.left && flake.x <= rect.right &&
        catchFlake((flake.x - rect.left) / rect.width, flake.y - rect.top, radius * .65))
      if (landed || flake.y > height + radius) {
        flake.y = -radius
        flake.x = Math.random() * width
        continue
      }
      const overContent = Math.min(flake.y - demoTop, closingTop - flake.y)
      const visibility = 1 - Math.max(0, Math.min(.7, overContent / 160))
      ctx.globalAlpha = visibility * (.54 + .22 * Math.sin(time + phase) + .2 * depth)
      ctx.drawImage(image, flake.x - radius, flake.y - radius, radius * 2, radius * 2)
    }
    frame = requestAnimationFrame(draw)
  }

  resize()
  frame = requestAnimationFrame(draw)
  window.addEventListener('resize', resize)
  return () => {
    cancelAnimationFrame(frame)
    window.removeEventListener('resize', resize)
  }
}
