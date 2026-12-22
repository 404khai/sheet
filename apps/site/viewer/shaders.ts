// Paper's shipped programs are the only source compiled here. A share supplies
// numeric uniforms and renderer-generated coverage, never executable code.
import registry from '../../native/crates/sheet-shaders/data/shaders.json'
import noiseUrl from '../../native/crates/sheet-shaders/data/noise.png?inline'
import { loadShader, type Ready, type Rect } from './session'
import { shaderWindow, type Camera } from './camera'

type Inputs = NonNullable<Awaited<ReturnType<typeof loadShader>>>
type Program = { handle: WebGLProgram; locations: Map<string, WebGLUniformLocation>; noise: boolean }
type Draw = { inputs: Inputs; program: Program; mask: WebGLTexture | null }

// Run the original vertex program in the shader's own unit square, then
// project the result onto the page. UVs stay fixed during pan and zoom.
const vertex = registry.vertex.replace('void main()', 'void paperVertex()') + `
uniform highp vec2 sheetOrigin, sheetX, sheetY;
uniform highp vec4 sheetBounds;
out highp vec2 sheetUV, sheetCoord;
void main() {
  paperVertex();
  highp vec2 uv = a_position.xy * vec2(.5, -.5) + .5;
  highp vec2 p = sheetOrigin + uv.x * sheetX + uv.y * sheetY;
  sheetUV = (p - sheetBounds.xy) / sheetBounds.zw;
  sheetCoord = (a_position.xy * .5 + .5) * u_resolution;
  gl_Position = vec4(p, 0., 1.);
}`

const composite = `
in highp vec2 sheetUV;
uniform bool sheetMasked;
uniform sampler2D sheetMask;
void main() {
  if (any(lessThan(sheetUV, vec2(0.))) || any(greaterThan(sheetUV, vec2(1.)))) discard;
  paperFragment();
  if (sheetMasked) {
    vec4 m = texture(sheetMask, sheetUV);
    if (m.a < .002) discard;
    fragColor.rgb = m.rgb * fragColor.a + m.a * fragColor.rgb;
  }
}`

function link(gl: WebGL2RenderingContext, name: string): Program | undefined {
  const source = registry.shaders.find(entry => entry.name === name)
  if (!source) return
  const handle = gl.createProgram()
  if (!handle) return
  function attach(type: number, code: string) {
    const shader = gl.createShader(type)
    if (!shader) return
    gl.shaderSource(shader, code)
    gl.compileShader(shader)
    gl.attachShader(handle, shader)
    gl.deleteShader(shader)
  }
  attach(gl.VERTEX_SHADER, vertex)
  // Patterns made of whole pixels count them from the shader's own corner, not the page's.
  attach(gl.FRAGMENT_SHADER, source.fragment.replace('out vec4 fragColor;', 'in highp vec2 sheetCoord;\nout vec4 fragColor;')
    .replaceAll('gl_FragCoord.xy', 'sheetCoord').replace('void main()', 'void paperFragment()') + composite)
  gl.linkProgram(handle)
  if (!gl.getProgramParameter(handle, gl.LINK_STATUS)) {
    console.warn('Could not animate ' + name + '. Showing the rendered still.', gl.getProgramInfoLog(handle))
    gl.deleteProgram(handle)
    return
  }
  const locations = new Map<string, WebGLUniformLocation>()
  const count = gl.getProgramParameter(handle, gl.ACTIVE_UNIFORMS)
  for (let i = 0; i < count; i++) {
    const info = gl.getActiveUniform(handle, i)
    if (!info) continue
    const loc = gl.getUniformLocation(handle, info.name)
    if (loc) locations.set(info.name.replace(/\[0\]$/, ''), loc)
  }
  return { handle, locations, noise: source.noise }
}

function texture(gl: WebGL2RenderingContext, image: TexImageSource) {
  const handle = gl.createTexture()
  if (!handle) return null
  gl.bindTexture(gl.TEXTURE_2D, handle)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image)
  return handle
}

function paint(gl: WebGL2RenderingContext, draw: Draw, bounds: Rect, camera: Camera, width: number, height: number, time: number) {
  const { program, mask, inputs } = draw
  gl.useProgram(program.handle)
  const loc = (name: string) => program.locations.get(name) ?? null
  const [a, b, c] = inputs.corners
  const { x, y, z } = camera
  const sx = 2 * z / width, sy = -2 * z / height
  const tx = 2 * x / width - 1, ty = 1 - 2 * y / height
  gl.uniform2f(loc('sheetOrigin'), tx + sx * a[0], ty + sy * a[1])
  gl.uniform2f(loc('sheetX'), sx * (b[0] - a[0]), sy * (b[1] - a[1]))
  gl.uniform2f(loc('sheetY'), sx * (c[0] - a[0]), sy * (c[1] - a[1]))
  gl.uniform4f(loc('sheetBounds'), tx + sx * bounds[0], ty + sy * bounds[1], sx * bounds[2], sy * bounds[3])
  gl.activeTexture(gl.TEXTURE1)
  gl.bindTexture(gl.TEXTURE_2D, mask)
  gl.uniform1i(loc('sheetMask'), 1)
  gl.uniform1i(loc('sheetMasked'), Number(mask !== null))
  const ratio = Math.min(gl.drawingBufferWidth / width * z, Math.sqrt(8_294_400 / (inputs.size[0] * inputs.size[1])))
  gl.uniform2f(loc('u_resolution'), inputs.size[0] * ratio, inputs.size[1] * ratio)
  gl.uniform1f(loc('u_pixelRatio'), ratio)
  gl.uniform1f(loc('u_time'), time * inputs.speed + inputs.frame / 1000)
  for (const [name, value] of Object.entries(inputs.uniforms)) {
    if (name === 'u_edges') gl.uniform1i(loc(name), Number(value))
    else if (typeof value === 'number') gl.uniform1f(loc(name), value)
    else if (value.length === 2) gl.uniform2fv(loc(name), value)
    else gl.uniform4fv(loc(name), value)
  }
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
}

type Viewport = { page: Ready['page']; camera: Camera; width: number; height: number; ratio: number }

// A single transparent GPU surface sits above the complete rendered page. It
// can stop, lose its context or be unsupported without blanking the artwork.
export function shaderPlayer(canvas: HTMLCanvasElement) {
  const gl = canvas.getContext('webgl2', { antialias: false, depth: false, powerPreference: 'low-power' })
  if (!gl) return
  const buffer = gl.createBuffer()
  if (!buffer) return
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(0)
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
  const reduce = matchMedia('(prefers-reduced-motion: reduce)')
  const programs = new Map<string, Program | undefined>()
  const pending = new Map<number, AbortController>()
  const loaded = new Map<number, Draw | undefined>()
  const noise = new Image()
  let noiseTexture: WebGLTexture | null = null
  let current: Viewport | undefined
  let area: ReturnType<typeof shaderWindow>
  let frame = 0
  let last = 0

  function render(now: number) {
    if (!gl || !current || !area || gl.isContextLost()) return
    const { page } = current
    const { camera, width, height } = area
    if (now - last >= 32 || !frame) {
      last = now
      gl.clear(gl.COLOR_BUFFER_BIT)
      let moving = false
      for (const slot of area.slots) {
        const draw = loaded.get(slot)
        const bounds = page.motion?.[slot]
        if (!draw || !bounds || (draw.program.noise && !noiseTexture)) continue
        if (draw.program.noise) {
          gl.useProgram(draw.program.handle)
          gl.uniform1f(draw.program.locations.get('u_noiseTextureAspectRatio') ?? null, noise.width / noise.height)
        }
        paint(gl, draw, bounds, camera, width, height, 4 + now / 1000)
        moving = true
      }
      if (!moving) { frame = 0; return }
    }
    frame = requestAnimationFrame(render)
  }

  function redraw() {
    cancelAnimationFrame(frame)
    frame = 0
    render(performance.now())
  }

  noise.onload = () => {
    gl.activeTexture(gl.TEXTURE0)
    noiseTexture = texture(gl, noise)
    redraw()
  }

  function pump() {
    if (!current || !gl || !area) return
    const { page } = current
    for (const slot of area.slots) {
      if (pending.size >= 2) break
      if (pending.has(slot) || loaded.has(slot)) continue
      const controller = new AbortController()
      pending.set(slot, controller)
      loadShader(page.index, slot, page.version, controller.signal).then(inputs => {
        try {
          if (controller.signal.aborted) return
          loaded.set(slot, undefined)
          if (!inputs) return
          const name = inputs.program
          if (!programs.has(name)) programs.set(name, link(gl, name))
          const program = programs.get(name)
          if (!program) return
          if (program.noise && !noise.src) noise.src = noiseUrl
          gl.activeTexture(gl.TEXTURE1)
          const mask = inputs.mask ? texture(gl, inputs.mask) : null
          if (inputs.mask && !mask) return
          loaded.set(slot, { program, mask, inputs })
          redraw()
        } finally {
          inputs?.mask?.close()
        }
      }).catch(() => {
        if (!controller.signal.aborted) {
          loaded.set(slot, undefined)
          console.warn('Shader playback unavailable. Showing the rendered still.')
        }
      }).finally(() => {
        if (pending.get(slot) === controller) { pending.delete(slot); pump() }
      })
    }
  }

  function reset() {
    for (const controller of pending.values()) controller.abort()
    pending.clear()
    for (const draw of loaded.values()) gl?.deleteTexture(draw?.mask ?? null)
    loaded.clear()
  }

  function update() {
    if (!current || !gl) return
    const { page, camera, ratio } = current
    area = reduce.matches || document.hidden ? undefined : shaderWindow(camera, current.width, current.height, page.motion ?? [])
    for (const [slot, controller] of pending) {
      if (!area?.slots.includes(slot)) { controller.abort(); pending.delete(slot) }
    }
    for (const [slot, draw] of loaded) {
      if (!area?.slots.includes(slot)) { gl.deleteTexture(draw?.mask ?? null); loaded.delete(slot) }
    }
    if (!area) {
      cancelAnimationFrame(frame)
      frame = 0
      gl.clear(gl.COLOR_BUFFER_BIT)
      return
    }
    const { left, top, width, height } = area
    canvas.style.transform = 'translate(' + left + 'px,' + top + 'px)'
    canvas.style.width = width + 'px'
    canvas.style.height = height + 'px'
    const scale = Math.min(ratio, Math.sqrt(2_500_000 / (width * height)))
    const w = Math.max(1, Math.round(width * scale)), h = Math.max(1, Math.round(height * scale))
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w
      canvas.height = h
    }
    gl.viewport(0, 0, w, h)
    pump()
    redraw()
  }

  reduce.addEventListener('change', update)
  document.addEventListener('visibilitychange', update)
  return {
    show(view: Viewport) {
      if (current?.page === view.page && current.camera === view.camera && current.width === view.width
        && current.height === view.height && current.ratio === view.ratio) return
      if (current?.page.version !== view.page.version || current.page.index !== view.page.index) reset()
      current = view
      update()
    },
    dispose() {
      current = undefined
      cancelAnimationFrame(frame)
      document.removeEventListener('visibilitychange', update)
      reduce.removeEventListener('change', update)
      noise.onload = null
      reset()
      for (const program of programs.values()) if (program) gl.deleteProgram(program.handle)
      gl.deleteTexture(noiseTexture)
      gl.deleteBuffer(buffer)
    },
  }
}
