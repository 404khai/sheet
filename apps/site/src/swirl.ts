import { ShaderMount, getShaderColorFromString, swirlFragmentShader } from '@paper-design/shaders'

export function mountSwirl(element: HTMLElement) {
  function palette(colors: string[]) {
    return {
      u_colorBack: getShaderColorFromString(colors[0]),
      u_colors: colors.map(getShaderColorFromString),
      u_colorsCount: colors.length,
    }
  }

  const shader = new ShaderMount(element, swirlFragmentShader, {
    u_fit: 2, u_scale: 1, u_rotation: 0, u_originX: .5, u_originY: .5,
    u_offsetX: 0, u_offsetY: 0, u_worldWidth: 0, u_worldHeight: 0,
    u_bandCount: 4, u_twist: .23, u_center: .11, u_proportion: .5, u_softness: .58,
    u_noise: .16, u_noiseFrequency: .22,
    ...palette(['#3550e1', '#fd6590', '#ffbc55']),
  }, undefined, 0, 650, 1, 320_000)
  return {
    setColors(colors: string[]) { shader.setUniforms(palette(colors)) },
    setMoving(active: boolean) { shader.setSpeed(active ? .46 : 0) },
    dispose() { shader.dispose() },
  }
}
