// `writan check <file>` and `writan render <file>` (src-tauri/src/headless.rs): Writan starts with
// a hidden window that loads this page instead of the app. It opens the document in the same
// engines the editors use, measuring text with this computer's fonts, then prints the layout
// check (check/) or writes a picture of each slide, page or sheet, drawn as view_document draws
// one. Nothing here touches the app's settings, tabs or analytics.

import { invoke } from '@tauri-apps/api/core'
import { checkDocument, plainProblem, type Checked } from './check'
import { refName, viewSheet } from './collab/agents/sheets'
import { viewSlide } from './collab/agents/slides'
import { viewPage } from './collab/agents/word'
import type { Answer } from './collab/agents/common'
import { onFontsChanged } from './engine/host'
import { engineKindOf } from './engine/kind'
import { SheetsEngine } from './engine/sheets/engine'
import { SlidesEngine } from './engine/slides/engine'
import { WordEngine } from './engine/word/engine'
import { readFile, writeFile } from './lib/platform'

interface Job {
  command: 'check' | 'render'
  file: string
  out: string | null
  width: number | null
  json: boolean
}

/** The widest picture `writan render --width` makes (src-tauri/src/headless.rs). */
const WIDEST = 8000
/** The most of a sheet one picture shows. */
const MAX_ROWS = 1000
const MAX_COLS = 100

const print = (text: string, error = false) => invoke('headless_print', { text, error })
const done = (code: number) => invoke('headless_done', { code })
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

const name = (path: string) => path.split(/[\\/]/).pop() ?? path
const stem = (path: string) => name(path).replace(/\.[^.]+$/, '')
const join = (dir: string, file: string) => `${dir.replace(/[\\/]+$/, '')}${dir.includes('\\') && !dir.includes('/') ? '\\' : '/'}${file}`

async function open(path: string): Promise<Checked> {
  const bytes = await readFile(path)
  const ext = name(path).split('.').pop()?.toLowerCase()
  const engine = engineKindOf(ext ?? '')
  if (engine === 'slides') return { kind: 'pptx', engine: await SlidesEngine.open(bytes) }
  if (engine === 'word') return { kind: 'docx', engine: await WordEngine.open(bytes) }
  return { kind: 'xlsx', engine: await SheetsEngine.open(bytes, name(path)) }
}

/** Lays out everything once, so every font the document uses is asked for. */
function touch(d: Checked) {
  if (d.kind === 'pptx') d.engine.slides.forEach((_, i) => d.engine.paintItems(i))
  else if (d.kind === 'docx') for (let p = 0; p < d.engine.state.page.total; p++) d.engine.paint(p, true)
  else d.engine.sheets.forEach((_, s) => d.engine.paint(s, 0, 60, 0, 30))
}

/** Waits until the fonts the document asked for have arrived and the engine has measured with them. */
async function settle(d: Checked) {
  let changed = true
  const stop = onFontsChanged(() => (changed = true))
  try {
    for (let round = 0; round < 20 && changed; round++) {
      changed = false
      touch(d)
      if (d.kind === 'docx' && !(await d.engine.drewWhole())) changed = true
      await document.fonts.ready
      // A font that loads tells the engine 30 ms later (host.ts).
      await sleep(150)
    }
  } finally {
    stop()
  }
}

function base64Bytes(data: string): Uint8Array {
  const bin = atob(data)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
  return out
}

async function check(job: Job, d: Checked): Promise<number> {
  const problems = checkDocument(d)
  if (job.json) {
    await print(JSON.stringify({ file: job.file, problems: problems.map(plainProblem) }, null, 2))
  } else if (!problems.length) {
    await print(`${name(job.file)}: no layout problems found.`)
  } else {
    await print(`${name(job.file)}: ${problems.length} ${problems.length === 1 ? 'problem' : 'problems'}`)
    for (const p of problems) await print(`${p.where}: ${p.text}${p.fix && p.apply ? ` Fix: ${p.fix}.` : ''}`)
  }
  return problems.length ? 1 : 0
}

async function render(job: Job, d: Checked): Promise<number> {
  const out = job.out ?? '.'
  const base = stem(job.file)
  const width = job.width ?? undefined
  const pictures: { file: string; draw: () => Promise<Answer> }[] = []
  if (d.kind === 'pptx') {
    const e = d.engine
    e.slides.forEach((_, i) => pictures.push({ file: `${base}-${i + 1}.png`, draw: () => viewSlide(e, { slide: i + 1, labels: false, width }, 'image/png', WIDEST) }))
  } else if (d.kind === 'docx') {
    const e = d.engine
    for (let p = 1; p <= e.state.page.total; p++) pictures.push({ file: `${base}-${p}.png`, draw: () => viewPage(e, { page: p, width }, 'image/png', WIDEST) })
  } else {
    const e = d.engine
    for (const [s, sheet] of e.sheets.entries()) {
      if (sheet.hidden) continue
      // The cells in use, as far as a picture can hold.
      const [rows, cols] = e.geometryOf(s).info.content
      const r1 = Math.min(Math.max(rows, 1), MAX_ROWS)
      const c1 = Math.min(Math.max(cols, 1), MAX_COLS)
      if (rows > MAX_ROWS || cols > MAX_COLS) await print(`writan: ${sheet.name} uses ${rows} rows and ${cols} columns; its picture shows the first ${r1} rows and ${c1} columns.`, true)
      const range = `A1:${refName(r1 - 1, c1 - 1)}`
      // The sheet's number keeps names like "Q1 Sales" and "Q1-Sales" apart.
      const safe = sheet.name.replace(/[\\/:*?"<>|\s]+/g, '-').replace(/^-+|-+$/g, '')
      pictures.push({ file: `${base}-${s + 1}${safe ? `-${safe}` : ''}.png`, draw: () => viewSheet(e, { sheet: sheet.name, range, labels: false, width }, 'image/png', WIDEST) })
    }
  }
  // One at a time, so a long document never holds more than one picture.
  for (const { file, draw } of pictures) {
    const picture = (await draw()).pictures?.[0]
    if (!picture) throw new Error(`${file} couldn’t be drawn.`)
    const path = join(out, file)
    await writeFile(path, base64Bytes(picture.data))
    await print(path)
  }
  return 0
}

async function run() {
  const job = await invoke<Job | null>('headless_job')
  if (!job) return
  let code = 2
  let d: Checked | null = null
  try {
    d = await open(job.file)
    await settle(d)
    code = job.command === 'check' ? await check(job, d) : await render(job, d)
  } catch (err) {
    await print(`writan: ${name(job.file)}: ${String((err as Error)?.message ?? err)}`, true)
    code = 2
  } finally {
    d?.engine.dispose()
  }
  await done(code)
}

void run()
