// A blur of our own: WebKit without a graphics card takes a tenth of a second for each of a canvas's.

/** How many pixels `blurAlpha` reads at a time, unless told a number of rows. */
const READ_AT_ONCE = 1 << 16

/**
 * How solid each pixel is once blurred as a Gaussian of this deviation does: three averages of the
 * pixels around, each way. `read` gives some rows' pixels, a few at a time to save memory.
 */
export function blurAlpha(read: (y: number, rows: number) => Uint8ClampedArray, w: number, h: number, deviation: number, rows = Math.max(1, Math.floor(READ_AT_ONCE / w))): Uint8Array<ArrayBuffer> {
  const blurs = deviation >= 0.3
  // The widths of three averages that spread as far together.
  const ideal = Math.sqrt(4 * deviation * deviation + 1)
  const low = Math.floor(ideal) - (Math.floor(ideal) % 2 ? 0 : 1)
  const lows = Math.round((12 * deviation * deviation - 3 * low * low - 12 * low - 9) / (-4 * low - 4))
  const past = low + 3
  // Blurred across, in 256ths, and turned on its side for each column to be a row.
  const turned = new Uint16Array(blurs ? w * h : 0)
  const out = new Uint8Array(w * h)
  let line = new Float32Array(Math.max(w, h) + 2 * past)
  let next = new Float32Array(line.length)
  // A box's shadow is mostly the same line again and again: the last one, and what became of it.
  const asked = new Float32Array(line.length)
  const answer = new Float32Array(line.length)
  const blurLine = (count: number) => {
    let same = past
    while (same < past + count && line[same] === asked[same]) same++
    if (same === past + count) return line.set(answer)
    asked.set(line)
    line.fill(0, past + count)
    for (let n = 0; n < 3; n++) {
      average(line, next, count, past, n < lows ? low : low + 2)
      ;[line, next] = [next, line]
      line.fill(0, past + count)
    }
    answer.set(line)
  }
  for (let top = 0; top < h; top += rows) {
    const px = read(top, Math.min(rows, h - top))
    for (let i = 0; i * w * 4 < px.length; i++) {
      if (!blurs) {
        for (let x = 0; x < w; x++) out[(top + i) * w + x] = px[(i * w + x) * 4 + 3]
        continue
      }
      for (let x = 0; x < w; x++) line[past + x] = px[(i * w + x) * 4 + 3]
      blurLine(w)
      for (let x = 0; x < w; x++) turned[x * h + top + i] = line[past + x] * 256
    }
  }
  if (!blurs) return out
  asked.fill(0)
  answer.fill(0)
  for (let x = 0; x < w; x++) {
    for (let y = 0; y < h; y++) line[past + y] = turned[x * h + y] / 256
    blurLine(h)
    for (let y = 0; y < h; y++) out[y * w + x] = line[past + y] + 0.5
  }
  return out
}

/**
 * Averages the `wide` numbers around each of `count`, which start at `at`. It's a small function
 * without branches because most exports blur only a few pictures, and browsers are quicker to
 * optimize one of those.
 */
function average(from: Float32Array, to: Float32Array, count: number, at: number, wide: number) {
  const first = at - (wide - 1) / 2
  let sum = 0
  for (let i = 0; i < wide; i++) sum += from[first + i]
  for (let i = 0; i < count; i++) {
    to[at + i] = sum / wide
    sum += from[first + i + wide] - from[first + i]
  }
}
