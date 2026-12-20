// The desktop editor's palette (theme.rs, editor_view/macos.rs) so a shared link reads like Sheet.
export const accents = {
  mono: { light: '#171717', dark: '#e5e5e5', ink: '#1c1c1c', swatch: ['#171717', '#e5e5e5'] },
  orange: { light: '#f0541a', dark: '#ff6a2b', ink: '#ffffff', swatch: ['#ce4604', '#ce4604'] },
  blue: { light: '#2563eb', dark: '#4d8dff', ink: '#ffffff', swatch: ['#0b5fff', '#0b5fff'] },
  violet: { light: '#7c3aed', dark: '#9a77ff', ink: '#ffffff', swatch: ['#7638ee', '#7638ee'] },
  green: { light: '#0f9d58', dark: '#1fb86b', ink: '#ffffff', swatch: ['#008349', '#008349'] },
  pink: { light: '#db2777', dark: '#f0549b', ink: '#ffffff', swatch: ['#d31570', '#d31570'] },
  teal: { light: '#0d8f86', dark: '#14a89d', ink: '#ffffff', swatch: ['#007f75', '#007f75'] },
} as const

export type Accent = keyof typeof accents

export function isAccent(value: unknown): value is Accent {
  return typeof value === 'string' && Object.hasOwn(accents, value)
}

export type Palette = ReturnType<typeof palette>

export function palette(dark: boolean, accent: Accent) {
  const hue = accents[accent]
  const tone = dark ? hue.dark : hue.light
  return {
    window: dark ? '#111114' : '#eeeef1',
    canvas: dark ? '#161618' : '#f8f8f9',
    dot: dark ? '#333337' : '#d4d4d8',
    float: dark ? '#29292d' : '#ffffff',
    ink: dark ? '#e5e5e5' : '#171717',
    muted: dark ? '#a1a1a1' : '#5c5c59',
    accent: tone,
    accentFill: hue.swatch[dark ? 1 : 0],
    accentInk: dark ? hue.ink : '#ffffff',
    // Mono spends its accent on controls only; selection keeps Sheet's blue.
    selection: accent === 'mono' ? (dark ? '#4d8dff' : '#2563eb') : tone,
  }
}

export function cssVariables(p: Palette) {
  return {
    '--window': p.window, '--canvas': p.canvas, '--float': p.float, '--ink': p.ink, '--muted': p.muted,
    '--accent': p.accent, '--accent-fill': p.accentFill, '--accent-ink': p.accentInk, '--selection': p.selection,
  } as Record<string, string>
}
