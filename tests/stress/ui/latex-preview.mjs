// Home's card for a .tex file shows page 1 of the PDF the LaTeX editor compiled (src/plugins/
// PluginEditor.tsx `compiledPreview`), drawn again when a compile after a save, or a recompile of
// the same source, shows a new PDF.
// A file that never compiled keeps the generic page shape. TeX is faked (window.__texFake), and
// the plugin comes from plugins/latex/dist, built here if it isn't there.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, shot, TMP } from './harness.mjs'

const ROOT = resolve(import.meta.dirname, '../../..')
const SAMPLES = resolve(import.meta.dirname, '../samples')
if (!existsSync(join(ROOT, 'plugins/latex/dist/index.js'))) {
  execFileSync(process.execPath, [join(ROOT, 'node_modules/vite/bin/vite.js'), 'build', '--config', 'plugins/latex/vite.config.ts', '--logLevel', 'warn'], { cwd: ROOT, stdio: 'inherit' })
}

const dir = join(TMP, `latex-preview-${process.pid}`)
mkdirSync(dir, { recursive: true })
const tex = join(dir, 'Pset 1.tex')
const broken = join(dir, 'Broken.tex')
writeFileSync(tex, '\\documentclass{article}\n\\begin{document}\nProblem Set 1\n\\end{document}\n')
writeFileSync(broken, '\\documentclass{article}\n\\begin{document}\n\\oops\n\\end{document}\n')
const pdfs = [readFileSync(join(SAMPLES, 'S1-pdf-evil-links.pdf')).toString('base64'), readFileSync(join(SAMPLES, 'dark-pages.pdf')).toString('base64')]

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false }, previewDelay: 1 }))
    localStorage.setItem('workspace.plugins', JSON.stringify({ latex: true }))
  },
})

const stored = () =>
  page.evaluate(
    () =>
      new Promise((res, rej) => {
        const q = indexedDB.open('writan-previews', 1)
        q.onupgradeneeded = () => q.result.createObjectStore('previews', { keyPath: 'path' })
        q.onerror = () => rej(q.error)
        q.onsuccess = () => {
          const r = q.result.transaction('previews').objectStore('previews').getAll()
          r.onsuccess = () => {
            q.result.close()
            res(Object.fromEntries(r.result.map((p) => [p.path, { type: p.type, size: p.bytes.byteLength, width: p.width, height: p.height, at: p.at, stamp: p.stamp }])))
          }
        }
      }),
  )
async function until(test, what, timeout = 20000) {
  const end = Date.now() + timeout
  for (;;) {
    const s = await stored()
    if (test(s)) return s
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${JSON.stringify(s)}`)
    await page.waitForTimeout(250)
  }
}
const home = async () => {
  await page.locator('.tab-home').click()
  await page.locator('.home').waitFor()
}

// A fake TeX: each compile returns the PDF `__texPdf` names, or none for a document with \oops.
await page.addInitScript((pdfs) => {
  const bytes = pdfs.map((b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)))
  window.__texPdf = 0
  window.__texCompiles = 0
  window.__texFake = {
    status: async () => ({ installed: true, distribution: 'Fake TeX', engines: ['pdflatex', 'xelatex', 'lualatex'] }),
    compile: async (source) => {
      window.__texCompiles++
      await new Promise((r) => setTimeout(r, 300))
      if (source.includes('\\oops')) return { pdf: null, log: '! Undefined control sequence.\nl.3 \\oops\n', file: 'Broken.tex' }
      return { pdf: bytes[window.__texPdf].slice(), log: '', file: 'Pset 1.tex' }
    },
  }
}, pdfs)

try {
  await start(page)

  // The first document opened: the preview code loads for it.
  await open(page, tex)
  const first = (await until((s) => s[tex], 'the LaTeX preview'))[tex]
  check('a compiled .tex file gets a preview', !!first, JSON.stringify(first))
  check('the preview is a small picture of a page', /^image\/(webp|jpeg)$/.test(first.type) && first.size < 60_000 && first.width <= 320 && first.height > first.width, `${first.type} ${first.size} B ${first.width}×${first.height}`)

  // Edit and save: the save comes before the compile of the new text, which then draws the preview again.
  await page.evaluate(() => (window.__texPdf = 1))
  const compiles = await page.evaluate(() => window.__texCompiles)
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('split')
  })
  await page.locator('.view[data-active=true] .cm-content').click()
  await page.keyboard.press('End')
  await page.keyboard.insertText('% edited')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  const second = (await until((s) => s[tex] && s[tex].stamp !== first.stamp, 'the redrawn LaTeX preview'))[tex]
  check('a compile after a save draws the preview again', second.at > first.at && (await page.evaluate(() => window.__texCompiles)) > compiles)
  check('the new preview shows the new PDF', second.size !== first.size || second.height !== first.height, `${first.size} B → ${second.size} B`)

  // Compile now, with the source unchanged: a file it inputs changed, so the PDF is new.
  await page.evaluate(() => (window.__texPdf = 0))
  await page.getByRole('button', { name: 'Compile now' }).click()
  const third = (await until((s) => s[tex] && s[tex].stamp !== second.stamp, 'the recompiled LaTeX preview'))[tex]
  check('a recompile of the same source that shows a new PDF draws the preview again', third.at > second.at && third.size === first.size, `${second.size} B → ${third.size} B`)

  // Never compiled to a PDF: no preview, and Home shows the generic page.
  await open(page, broken)
  await page.waitForFunction(() => window.__texCompiles >= 4, null, { timeout: 15000 })
  await page.waitForTimeout(3000)
  check('a .tex file with no PDF gets no preview', !(await stored())[broken])

  await home()
  const card = (name) => page.locator('.recent-card').filter({ has: page.locator('.recent-name', { hasText: new RegExp(`^${name}$`) }) })
  await card('Pset 1.tex').locator('.rt-shot img').waitFor()
  check('Home shows the compiled .tex file’s first page', (await card('Pset 1.tex').locator('.rt-shot img').count()) === 1)
  check('the uncompiled .tex file keeps the generic page', (await card('Broken.tex').locator('.rt-shot').count()) === 0 && (await card('Broken.tex').locator('.rt-page').count()) === 1)
  if (process.env.SHOTS) await shot(page, join(process.env.SHOTS, 'home-latex-preview.png'), '.home')

  // Reopening the unchanged file, which compiles to the same PDF, reuses the stored preview. The
  // fake file system keeps saves in memory: put the saved text on disk for the reload.
  writeFileSync(tex, Buffer.from(await page.evaluate((path) => Array.from(window.__fake.files.get(path)), tex)))
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 2, null, { timeout: 15000 })
  await home()
  await card('Pset 1.tex').locator('.rt-shot img').waitFor()
  check('Home shows the stored preview after a reload', (await card('Pset 1.tex').locator('.rt-shot img').count()) === 1)
  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === path).id)
  }, tex)
  await page.waitForFunction(() => window.__texCompiles >= 1, null, { timeout: 15000 })
  await page.waitForTimeout(4000)
  check('an unchanged .tex file is not drawn again', (await stored())[tex]?.at === third.at)
} catch (err) {
  check('latex previews', false, err.message)
} finally {
  await done(browser, logs)
}
