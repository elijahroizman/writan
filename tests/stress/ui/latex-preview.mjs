// Home's card for a .tex file shows page 1 of the PDF the LaTeX editor compiled (src/plugins/
// PluginEditor.tsx `compiledPreview`), drawn again when a compile after a save, or a recompile of
// the same source, shows a new PDF.
// A file that never compiled keeps the generic page shape. TeX is faked (window.__texFake), and
// the plugin comes from plugins/latex/dist, built here if it isn't there.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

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

/** A PDF of blank A4 pages. */
function blankPdf(count) {
  const objects = ['<</Type/Catalog/Pages 2 0 R>>', `<</Type/Pages/Count ${count}/Kids[${Array.from({ length: count }, (_, i) => `${i + 3} 0 R`).join(' ')}]>>`]
  for (let i = 0; i < count; i++) objects.push('<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>')
  let out = '%PDF-1.4\n'
  const at = objects.map((body, i) => {
    const offset = out.length
    out += `${i + 1} 0 obj${body}endobj\n`
    return offset
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer<</Size ${objects.length + 1}/Root 1 0 R>>\nstartxref\n${xref}\n%%EOF`).toString('base64')
}

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false }, previewDelay: 1 }))
    localStorage.setItem('workspace.plugins', JSON.stringify({ latex: true }))
  },
})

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
  await page.locator('.view[data-active=true] .tex-pdf [data-page-number="1"]').waitFor()

  await page.evaluate(() => (window.__texPdf = 1))
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('split')
  })
  const active = page.locator('.view[data-active=true]')

  // An error can end the document early. The preview goes back to the reader's place once it's whole.
  const notes = join(dir, 'Notes.tex')
  mkdirSync(join(dir, 'chapters'), { recursive: true })
  writeFileSync(join(dir, 'chapters/sums.tex'), 'One.\nTwo.\n\\oops three.\n')
  writeFileSync(notes, '\\documentclass{article}\n\\begin{document}\n\\input{chapters/sums}\n\\end{document}\n')

  // A missing package is offered, installed only after a yes, and the document compiled again.
  await page.evaluate(() => {
    const inner = window.__TAURI_INTERNALS__.invoke
    window.__installs = []
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'tex_missing_files') return { files: window.__installs.length ? [] : args.files.filter((f) => f === 'siunitx.sty'), installable: true }
      if (cmd === 'tex_install_files') return void window.__installs.push(args.files)
      return inner(cmd, args, opts)
    }
    window.__texFake.compile = async () => ({ pdf: null, file: '/build/Notes.tex', log: window.__installs.length ? 'No pages of output.' : "! LaTeX Error: File `siunitx.sty' not found.\n\nl.2 \\begin\n" })
  })
  await open(page, notes)
  await active.getByRole('button', { name: 'Compile now' }).click()
  const offer = active.getByRole('button', { name: 'Install siunitx…' })
  await offer.click()
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  check('a missing package isn’t installed without a yes', await page.evaluate(() => !window.__installs.length))
  await offer.click()
  await page.getByRole('button', { name: 'Install', exact: true }).click()
  await active.locator('.tex-missing').waitFor({ state: 'detached' })
  check('a yes installs the package and compiles again', await page.evaluate(() => JSON.stringify(window.__installs) === '[["siunitx.sty"]]'))

  // A chapter compiles the document it's part of, and says which of the two an error is in.
  const sums = join(dir, 'chapters/sums.tex')
  await page.evaluate(({ notes, pdf }) => {
    const inner = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'tex_project') return args.path.endsWith('sums.tex') ? { root: notes, files: [notes, args.path] } : { root: null, files: [] }
      // The chapter is on the second page.
      if (cmd === 'tex_sync') return args.query.path?.endsWith('sums.tex') ? { page: 2, x: 100, y: 100 } : null
      if (cmd === 'tex_symbols') return { labels: ['eq:far'], cites: [{ key: 'knuth', title: 'The TeXbook' }] }
      if (cmd === 'tex_stale') return !!window.__stale
      return inner(cmd, args, opts)
    }
    window.__sources = []
    window.__texFake.compile = async (source) => {
      window.__sources.push(source)
      await new Promise((r) => setTimeout(r, 400))
      const log = '(/build/Notes.tex (./chapters/sums.tex\n./chapters/sums.tex:3: Undefined control sequence.\nl.3 \\oops\n three.\n)\n/build/Notes.tex:4: Extra }.\nl.4 }\n\n)'
      return { pdf: Uint8Array.from(atob(pdf), (c) => c.charCodeAt(0)), file: '/build/Notes.tex', log }
    }
  }, { notes, pdf: blankPdf(2) })
  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    const tab = ws.tabs.find((t) => t.path === path)
    return tab && ws.closeTab(tab.id)
  }, sums)
  await open(page, sums)
  await active.locator('.tex-root').filter({ hasText: 'Part of Notes.tex.' }).waitFor()
  check('a chapter compiles its document', (await page.evaluate(() => window.__sources.at(-1))).includes('\\input{chapters/sums}'))

  // A file from an older editor keeps its encoding and line endings, and TeX gets readable text.
  const old = join(dir, 'Vieux.tex')
  writeFileSync(old, Buffer.from('\\documentclass{article}\r\n\\usepackage[latin1]{inputenc}\r\n\\begin{document}\r\nCaf\xe9\r\n\\end{document}\r\n', 'latin1'))
  await page.evaluate(() => (window.__texFake.compile = async (source) => ({ pdf: null, log: (window.__texSource = source), file: 'Vieux.tex' })))
  await open(page, old)
  await page.waitForFunction(() => window.__texSource?.includes('Café'))
  check('TeX is told the text it gets is UTF-8', await page.evaluate(() => window.__texSource.includes('\\usepackage[utf8]{inputenc}')))
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).viewMode('split'))
  await active.locator('.cm-line', { hasText: 'Café' }).click()
  await page.keyboard.press('End')
  await page.keyboard.type(' à')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.dirty))
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  const saved = Buffer.from(await page.evaluate((p) => [...window.__fake.files.get(p)], old)).toString('latin1')
  check('saving keeps the letters, encoding and line endings', saved.endsWith('[latin1]{inputenc}\r\n\\begin{document}\r\nCaf\xe9 \xe0\r\n\\end{document}\r\n'), JSON.stringify(saved))

  // Nothing more is coming when the TeX here doesn't have the engine a document asks for.
  const lua = join(dir, 'Lua.tex')
  writeFileSync(lua, '% !TEX program = lualatex\n\\documentclass{article}\n\\begin{document}\nHi\n\\end{document}\n')
  await page.evaluate(() => (window.__texFake.status = async () => ({ installed: true, distribution: 'Fake TeX', engines: ['pdflatex'] })))
  await open(page, lua)
  await active.getByText('No PDF yet.').waitFor()
} catch (err) {
  check('latex previews', false, err.message)
} finally {
  await done(browser, logs)
}
