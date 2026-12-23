/** The shape of some text drawn under it: how far across and down, how blurred (pixels, as in CSS), and its color. */
export type TextShadow = [x: number, y: number, blur: number, color: string]

/** How far shadows reach past the text, in pixels. */
export const shadowReach = (shadows: TextShadow[] = []) => Math.ceil(Math.max(0, ...shadows.map(([x, y, blur]) => Math.max(Math.abs(x), Math.abs(y)) + blur * 1.5)))

/** Draws only the shadows of what `draw` draws, with `scale` canvas pixels to one of theirs. */
export function drawShadows(ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, shadows: TextShadow[] = [], scale: number, draw: () => void) {
  // The text itself goes past the canvas's edge: what a shadow's offset is measured in isn't turned or scaled with the canvas.
  const away = 20000
  for (const [x, y, blur, color] of shadows) {
    ctx.save()
    const m = ctx.getTransform()
    ctx.setTransform(m.a, m.b, m.c, m.d, m.e - away, m.f)
    ctx.shadowOffsetX = away + x * scale
    ctx.shadowOffsetY = y * scale
    ctx.shadowBlur = blur * scale
    ctx.shadowColor = color
    ctx.fillStyle = '#000000'
    draw()
    ctx.restore()
  }
}
