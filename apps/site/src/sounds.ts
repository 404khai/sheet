import { bind, defineTheme, play, setTheme, stopAll, unlock } from '@anaarsonist/ruido'
import { air, click, knock, noise, struck, tick, tone } from '@anaarsonist/ruido/layers'

const variation = { pitch: .028, level: .075, time: .045 }

// Compact, dry materials. Offsets and envelopes are in seconds. No background
// loop or room tail, even when several controls are used in quick succession.
const cues = {
  tap: {
    vary: variation,
    layers: [knock(325, { peak: .16 }), click(2380, { peak: .28, decay: .012 })],
  },
  select: {
    vary: variation,
    layers: [
      struck({ frequency: 660, material: 'wood', peak: .125, decay: .105 }),
      tick(2560, { peak: .14, decay: .014 }),
    ],
  },
  on: {
    layers: [knock(290, { peak: .14 }), click(1770), knock(564, { offset: .022, peak: .12, decay: .048 })],
  },
  off: {
    gain: .85,
    layers: [click(1460), knock(384, { peak: .13 }), knock(208, { offset: .019, peak: .16, decay: .053 })],
  },
  open: {
    layers: [
      air(690, 2820, { attack: .017, decay: .14, peak: .36 }),
      tone({ frequency: 370, glideTo: 645, glideTime: .045, peak: .105, attack: .004, decay: .145 }),
      tick(2300, { offset: .036, peak: .16 }),
    ],
  },
  close: {
    gain: .7,
    layers: [
      air(2100, 620, { attack: .008, decay: .118, peak: .4 }),
      knock(241, { offset: .027, peak: .19, decay: .075 }),
    ],
  },
  // A page curls, brushes past the next one, then lands on the desk.
  turn: {
    gain: 1.32,
    vary: variation,
    layers: [
      tick(1820, { peak: .21, decay: .015, pan: -.14 }),
      air(850, 3300, { color: 'white', attack: .025, decay: .115, peak: .19, pan: -.09 }),
      air(2400, 680, { color: 'white', offset: .041, attack: .018, decay: .105, peak: .13, pan: .13 }),
      knock(270, { offset: .078, peak: .1, decay: .052 }),
    ],
  },
  stamp: {
    gain: .63,
    vary: variation,
    layers: [
      knock(194, { peak: .22, decay: .087 }),
      noise({ type: 'bandpass', frequency: 930, q: .7, peak: .27, decay: .039 }),
      click(2700, { offset: .027, peak: .21, decay: .017 }),
    ],
  },
  paint: {
    gain: .83,
    vary: variation,
    layers: [
      tone({ frequency: 455, glideTo: 1070, glideTime: .045, attack: .003, decay: .125, peak: .11 }),
      knock(265, { peak: .11, decay: .057 }),
    ],
  },
  lift: {
    vary: variation,
    layers: [
      air(1200, 3400, { color: 'white', attack: .014, decay: .075, peak: .17 }),
      tone({ frequency: 335, glideTo: 510, glideTime: .029, peak: .093, decay: .09 }),
    ],
  },
  snap: {
    gain: .86,
    vary: variation,
    layers: [
      click(1940, { peak: .31, decay: .01 }),
      knock(245, { peak: .16, decay: .067 }),
      struck({ frequency: 730, material: 'wood', offset: .019, decay: .084, peak: .08 }),
    ],
  },
  notch: {
    vary: variation,
    minInterval: .065,
    layers: [tick(1830, { peak: .17, decay: .012 }), knock(520, { peak: .092, decay: .029 })],
  },
  start: {
    layers: [
      knock(264, { peak: .14 }),
      air(465, 2620, { color: 'white', attack: .045, decay: .155, peak: .135 }),
      struck({ frequency: 785, material: 'marimba', offset: .049, peak: .091, decay: .17 }),
    ],
  },
  propeller: {
    gain: .86,
    layers: [
      click(1890, { peak: .2 }),
      noise({ color: 'brown', type: 'lowpass', frequency: 520, glideTo: 980, attack: .06, decay: .26,
        peak: .32, tremolo: { rate: 28, depth: .85 } }),
      tone({ frequency: 122, glideTo: 258, glideTime: .115, attack: .024, decay: .22, peak: .08 }),
    ],
  },
  day: {
    layers: [
      air(870, 3500, { peak: .29, attack: .024, decay: .23 }),
      tone({ frequency: 702, glideTo: 1270, glideTime: .063, attack: .01, decay: .169, peak: .064 }),
      struck({ frequency: 1568, material: 'glass', offset: .069, peak: .041, decay: .29, shimmer: 7 }),
    ],
  },
  night: {
    gain: .78,
    layers: [
      tone({ frequency: 735, glideTo: 391, glideTime: .084, attack: .008, decay: .22, peak: .078 }),
      struck({ frequency: 522, material: 'glass', offset: .061, peak: .064, decay: .34, shimmer: 6, hardness: 0 }),
    ],
  },
  success: {
    gain: .94,
    layers: [
      knock(400, { peak: .103, decay: .05 }),
      struck({ frequency: 853, material: 'marimba', peak: .095, decay: .15 }),
      struck({ frequency: 1280, material: 'glass', peak: .079, offset: .061, decay: .26, hardness: 0 }),
    ],
  },
  error: {
    gain: .65,
    layers: [
      struck({ frequency: 340, material: 'wood', peak: .117, decay: .14 }),
      knock(176, { offset: .065, peak: .165, decay: .105 }),
    ],
  },
}

export const sheetSounds = defineTheme({ name: 'sheet', cues, space: null, gain: .58 })

/** Bind once for the page, including dialogs rendered through React portals. */
export function bindSounds() {
  setTheme(sheetSounds)
  const unbind = bind()
  window.addEventListener('pagehide', stopAll)
  return () => {
    unbind()
    window.removeEventListener('pagehide', stopAll)
  }
}

export function playSound(name: keyof typeof cues, pitch = 0) {
  play(name, { pitch })
}

// Clipboard results arrive asynchronously. Unlock inside the initiating gesture.
export function prepareCopySound() {
  void unlock().catch(() => {})
}

const positions = new WeakMap<HTMLInputElement, number>()

/** Ten detents across each slider, regardless of its precision. */
export function scrubSound({ currentTarget: input }: { currentTarget: HTMLInputElement }) {
  const minimum = Number(input.min)
  const stop = Math.round(10 * (input.valueAsNumber - minimum) / (Number(input.max) - minimum))
  if (positions.get(input) === stop) return
  positions.set(input, stop)
  playSound('notch', stop - 5)
}
