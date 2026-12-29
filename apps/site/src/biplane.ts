// A small, editable Three.js scene for Sheet. Install three and @types/three,
// size a canvas with CSS, then call mount(canvas) and dispose() on unmount.
import * as THREE from 'three'

export function createScene(aspect = 1) {
  const scene = new THREE.Scene()
  const camera = new THREE.PerspectiveCamera(38, aspect, 0.1, 100)
  camera.position.z = 7.3
  const plane = new THREE.Group()
  plane.rotation.set(0.225, 0.83, -0.265, 'YXZ')
  scene.add(plane)

  const red = 0xff4526
  const yellow = 0xffb413
  const blue = 0x122239
  const cream = 0xfff5dc
  const steel = 0x91a9c2
  const pi = Math.PI
  const sphere = new THREE.SphereGeometry(1, 24, 16)

  function part(geometry: THREE.BufferGeometry, color: number, x: number, y: number, z: number, parent = plane) {
    const metal = color === steel
    const mesh = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({
      color, roughness: metal ? .28 : .42, metalness: metal ? .4 : .03,
    }))
    mesh.position.set(x, y, z)
    parent.add(mesh)
    return mesh
  }

  function oval(color: number, x: number, y: number, z: number, w: number, h: number, d: number, parent = plane) {
    const mesh = part(sphere, color, x, y, z, parent)
    mesh.scale.set(w, h, d)
    return mesh
  }

  // Cylinders along the length of the fuselage. The nose points down the -X axis.
  function body(color: number, start: number, end: number, a: number, b: number) {
    const mesh = part(new THREE.CylinderGeometry(b, a, end - start, 48), color, (start + end) / 2, 0, 0)
    mesh.rotation.z = -pi / 2
  }
  body(yellow, -1.14, -.98, .389, .42)
  body(blue, -.982, -.946, .422, .422)
  body(red, -.947, -.42, .42, .415)
  body(red, -.421, .05, .415, .36)
  body(red, .049, 1.01, .36, .182)
  body(cream, 1.009, 1.12, .182, .161)
  body(red, 1.119, 1.69, .161, .065)
  oval(red, 1.675, 0, 0, .08, .069, .069)
  oval(blue, -1.135, 0, 0, .064, .355, .355)

  // A pair of rounded wings with bands near their tips.
  function wing(y: number, center: number, span: number) {
    for (const side of [-1, 1]) {
      function panel(start: number, end: number, color: number) {
        const mesh = part(new THREE.CylinderGeometry(1, 1, end - start, 32), color, center, y, side * (start + end) / 2)
        mesh.rotation.x = pi / 2
        mesh.scale.set(.442, 1, .063)
      }
      panel(0, span - .32, red)
      panel(span - .321, span - .17, cream)
      panel(span - .171, span, red)
      oval(red, center, y, side * span, .442, .063, .224)
    }
  }
  wing(.909, -.55, 1.91)
  wing(-.285, -.31, 1.78)
  oval(red, 1.41, .24, 0, .28, .46, .063).rotation.z = -.36
  oval(red, 1.41, .033, 0, .342, .056, .73)

  const strut = new THREE.CylinderGeometry(1, 1, 1, 12)
  type Point = [number, number, number]
  function rod(a: Point, b: Point, radius: number, color = blue) {
    const vector = new THREE.Vector3(...b).sub(new THREE.Vector3(...a))
    const mesh = part(strut, color, (a[0]+b[0])/2, (a[1]+b[1])/2, (a[2]+b[2])/2)
    mesh.scale.set(radius, vector.length(), radius)
    mesh.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), vector.normalize())
  }
  for (const s of [-1, 1]) {
    const outer = 1.34 * s
    rod([-.3, -.28, outer], [-.85, .909, outer], .029)
    rod([-.3, -.28, outer], [-.26, .909, outer], .029)
    rod([-.66, .18, s * .23], [-.82, .909, s * .44], .025)
    rod([-.48, .18, s * .26], [-.26, .909, s * .44], .025)
    rod([-.85, .909, outer], [-.58, -.28, .35 * s], .007, steel)
    rod([-.91, -.19, .23 * s], [-.56, -.77, .43 * s], .03)
    rod([.03, -.25, .2 * s], [-.56, -.77, .43 * s], .03)
    const tire = part(new THREE.TorusGeometry(.153, .066, 14, 32), blue, -.56, -.77, .47 * s)
    oval(steel, -.56, -.77, tire.position.z, .123, .05, .123).rotation.x = pi / 2
    oval(yellow, -.56, -.77, .52 * s, .065, .065, .027)
    oval(cream, 1.46, .42, .053 * s, .119, .119, .018)
    oval(blue, 1.46, .42, .067 * s, .072, .072, .014)
    oval(cream, .51, .025, .272 * s, .14, .14, .035).rotation.y = .18 * s
    oval(yellow, .51, .025, .301 * s, .075, .075, .014).rotation.y = .18 * s
  }
  rod([-.56, -.77, -.47], [-.56, -.77, .47], .036, steel)

  // Cockpit, pilot with flying goggles, and a long scarf.
  oval(blue, .34, .314, 0, .378, .095, .245).rotation.z = -.12
  oval(yellow, .38, .452, 0, .203, .178, .194)
  oval(cream, .34, .642, 0, .214, .216, .225)
  oval(blue, .365, .739, 0, .235, .168, .254)
  for (const s of [-1, 1]) {
    oval(blue, .38, .65, .218 * s, .098, .122, .041)
    oval(yellow, .38, .65, .248 * s, .056, .085, .021)
    oval(blue, .153, .682, .115 * s, .061, .101, .112)
    oval(0x74cafa, .118, .687, .119 * s, .05, .075, .079)
    oval(cream, .081, .717, .123 * s, .012, .012, .016)
  }
  oval(red, .357, .486, 0, .235, .075, .24)
  oval(red, .73, .55, 0, .34, .048, .11).rotation.z = .2
  oval(red, 1.12, .605, 0, .181, .04, .11).rotation.z = -.18

  const propeller = new THREE.Group()
  propeller.position.x = -1.233
  propeller.userData.spin = [4.6, 0, 0]
  plane.add(propeller)
  for (const s of [-1, 1]) {
    oval(blue, 0, .43 * s, 0, .048, .38, .089, propeller).rotation.y = .38
    oval(yellow, 0, .76 * s, 0, .034, .078, .059, propeller).rotation.y = .38
  }
  oval(red, -1.252, 0, 0, .206, .184, .184)
  oval(cream, -1.43, 0, 0, .046, .075, .075)

  const key = new THREE.DirectionalLight(0xfff1de, 2.45)
  key.position.set(-4, 6, 4)
  const rim = new THREE.DirectionalLight(0xd2e6ff, 2.35)
  rim.position.set(3, 5, -4)
  scene.add(key, rim, new THREE.AmbientLight(0xffffff, 1.7))

  function update(seconds: number) {
    propeller.rotation.x = .55 + seconds * propeller.userData.spin[0]
  }
  return { scene, camera, update }
}

// Draw on demand while paused, and suspend the render loop off screen.
export default function mount(canvas: HTMLCanvasElement) {
  const { scene, camera, update } = createScene()
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true })
  const angles = new THREE.Euler(0, 0, 0, 'YXZ')
  const reduced = matchMedia('(prefers-reduced-motion: reduce)')
  let moving = !reduced.matches
  let visible = false
  let elapsed = 0
  let last = 0
  let frame = 0
  let drag: { id: number; x: number; y: number } | null = null

  // Fit the wings even when the camera is directly above the plane. Project
  // mesh bounds only on orbit or resize. The visitor's zoom stays independent.
  const corners: THREE.Vector3[] = []
  scene.updateMatrixWorld()
  scene.traverse(object => {
    if (!(object instanceof THREE.Mesh)) return
    const geometry = object.geometry
    if (!geometry.boundingBox) geometry.computeBoundingBox()
    const { min, max } = geometry.boundingBox
    for (const x of [min.x, max.x]) for (const y of [min.y, max.y]) for (const z of [min.z, max.z]) {
      corners.push(new THREE.Vector3(x, y, z).applyMatrix4(object.matrixWorld))
    }
  })
  const viewPoint = new THREE.Vector3()
  function framePlane() {
    camera.quaternion.setFromEuler(angles)
    camera.position.set(0, 0, 7.3).applyQuaternion(camera.quaternion)
    camera.updateMatrixWorld()
    let halfHeight = .34 / Math.min(1.45, camera.aspect)
    for (const corner of corners) {
      const { x, y, z } = viewPoint.copy(corner).applyMatrix4(camera.matrixWorldInverse)
      halfHeight = Math.max(halfHeight, 1.03 * Math.max(Math.abs(x) / camera.aspect, Math.abs(y)) / -z)
    }
    camera.fov = 2 * Math.atan(halfHeight) * 180 / Math.PI
    requestDraw()
  }

  function draw(time: number) {
    frame = 0
    if (!visible || document.hidden) return
    if (moving) {
      elapsed += Math.min(50, time - last) / 1000
      last = time
      requestDraw()
    }
    camera.updateProjectionMatrix()
    update(elapsed)
    renderer.render(scene, camera)
  }
  function requestDraw() {
    if (!frame) frame = requestAnimationFrame(draw)
  }
  function resize() {
    const w = Math.max(1, canvas.clientWidth)
    const h = Math.max(1, canvas.clientHeight)
    camera.aspect = w / h
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2))
    renderer.setSize(w, h, false)
    framePlane()
  }
  function orbit(x: number, y: number) {
    angles.y -= x
    angles.x = THREE.MathUtils.clamp(angles.x - y, -1.5, 1.5)
    framePlane()
  }
  function zoom(scale: number) {
    camera.zoom = THREE.MathUtils.clamp(camera.zoom * scale, .6, 2.2)
    requestDraw()
  }
  function reset() {
    angles.set(0, 0, 0)
    camera.zoom = 1
    framePlane()
  }
  function play(active: boolean) {
    moving = active
    requestDraw()
  }

  const size = new ResizeObserver(resize)
  size.observe(canvas)
  resize()
  const seen = new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    requestDraw()
  })
  seen.observe(canvas)
  const events = new AbortController()
  const { signal } = events
  const previous = canvas.style.touchAction
  canvas.style.touchAction = 'none'
  document.addEventListener('visibilitychange', requestDraw, { signal })
  reduced.addEventListener('change', () => play(!reduced.matches), { signal })
  canvas.addEventListener('pointerdown', e => {
    if (!e.isPrimary || e.button !== 0) return
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY }
    canvas.setPointerCapture(e.pointerId)
  }, { signal })
  canvas.addEventListener('pointermove', e => {
    if (!drag || e.pointerId !== drag.id) return
    orbit((e.clientX - drag.x) * .012, (e.clientY - drag.y) * .012)
    drag.x = e.clientX
    drag.y = e.clientY
  }, { signal })
  canvas.addEventListener('lostpointercapture', () => { drag = null }, { signal })
  canvas.addEventListener('keydown', e => {
    switch (e.key) {
      case 'ArrowLeft': orbit(-.22, 0); break
      case 'ArrowRight': orbit(.22, 0); break
      case 'ArrowUp': orbit(0, -.22); break
      case 'ArrowDown': orbit(0, .22); break
      case '+': case '=': zoom(1.15); break
      case '-': zoom(1 / 1.15); break
      case 'Home': case 'Enter': reset(); break
      default: return
    }
    e.preventDefault()
  }, { signal })
  function dispose() {
    cancelAnimationFrame(frame)
    events.abort()
    seen.disconnect()
    size.disconnect()
    canvas.style.touchAction = previous
    scene.traverse(object => {
      if (!(object instanceof THREE.Mesh)) return
      object.geometry.dispose()
      object.material.dispose()
    })
    renderer.dispose()
  }
  return { dispose, play, zoom, reset }
}
