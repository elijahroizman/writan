// TEMPORARY (removed before merge): decodes every HEIC in a folder with libheif-js, as heicPixels.ts
// does in its worker, one after another. Prints the time and the process's peak memory.
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { heicPixels } from '../../src/lib/images/heicPixels.ts'

const dir = process.argv[2]
const files = readdirSync(dir).filter((f) => /\.heic$/i.test(f)).sort()
const start = performance.now()
for (const f of files) {
  const t = performance.now()
  const { width, height } = await heicPixels(readFileSync(join(dir, f)))
  console.log(`${f} ${width}x${height} ${(performance.now() - t).toFixed(0)} ms`)
}
const total = performance.now() - start
console.log(`libheif-js: ${files.length} photos in ${total.toFixed(0)} ms, peak RSS ${(process.resourceUsage().maxRSS / 1024).toFixed(0)} MB`)
