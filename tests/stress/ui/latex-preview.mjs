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
  // The source's colors read on the page in light and dark: 4.5:1, WCAG's ratio for text.
  for (const mode of ['light', 'dark']) {
    await page.evaluate((mode) => window.__workspace.useWorkspace.getState().setThemeMode(mode), mode)
    const low = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('i'))
      const luminance = (color) => {
        probe.style.color = color
        const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g).slice(0, 3).map((v) => (v / 255 <= 0.03928 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4))
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
      }
      const page = luminance('var(--panel)')
      const names = ['command', 'keyword', 'string', 'number', 'variable', 'invalid']
      const ratios = names.map((name) => {
        const text = luminance(`var(--tex-${name})`)
        return [name, (Math.max(text, page) + 0.05) / (Math.min(text, page) + 0.05)]
      })
      probe.remove()
      return ratios.filter(([, ratio]) => !(ratio >= 4.5)).map(([name, ratio]) => `${name} ${ratio.toFixed(2)}`)
    })
    check(`the LaTeX source's colors read on a ${mode} page`, low.length === 0, low.join())
  }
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

  // The native test uses real TeX. Here exercise the viewer, tab switch and caret
  // with a fixed pair of matches, including an input with no PDF of its own.
  const chapter = join(dir, 'Chapter one.tex')
  writeFileSync(chapter, '% first line\nAn included paragraph.\n')
  await page.evaluate((chapter) => {
    const inner = window.__TAURI_INTERNALS__.invoke
    const main = window.__workspace.useWorkspace.getState().activeId
    window.__syncQueries = []
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd !== 'tex_sync') return inner(cmd, args, opts)
      const { key, query } = args
      window.__syncQueries.push(query)
      if (key !== main) return null
      if (query.page === 1) return window.__input ? { path: chapter, line: 2 } : { path: null, line: 3 }
      if (query.path === chapter && query.line === 2) return { page: 1, x: 100, y: 120 }
      return null
    }
    window.__texFake.compile = async () => ({ pdf: null, file: 'chapter.tex', log: 'No pages of output.' })
  }, chapter)
  const active = page.locator('.view[data-active=true]')
  const firstPage = active.locator('.tex-pdf [data-page-number="1"]')
  const spot = { position: { x: 80, y: 90 } }
  await firstPage.dblclick(spot)
  await page.waitForTimeout(450)
  check('a double-click stays in the PDF', await page.evaluate(() => !window.__syncQueries.length))
  await firstPage.click(spot)
  await active.locator('.cm-activeLine').filter({ hasText: 'Problem Set 1' }).waitFor()
  check('clicking the PDF shows and focuses its source line', await active.locator('.cm-content').evaluate((el) => el === document.activeElement))
  await page.evaluate(() => { window.__input = true })
  await firstPage.click(spot)
  await active.locator('.cm-activeLine').filter({ hasText: 'An included paragraph.' }).waitFor()
  await active.getByRole('button', { name: 'Show in PDF' }).click()
  await firstPage.locator('.pdf-sync-point').waitFor()
  check('Show in PDF returns from the included file to the parent preview', await active.locator('.cm-content').getByText('Problem Set 1').isVisible())
  await active.getByRole('button', { name: 'Compile now' }).click()
  await active.locator('.tex-empty').waitFor()
  await active.getByRole('button', { name: 'Show in PDF' }).click()
  await active.locator('.tex-status').filter({ hasText: 'No SyncTeX match' }).waitFor()
  check('an empty build drops the old sync map', await page.evaluate(() => window.__syncQueries.length === 3))

  // An error can end the document early. The preview goes back to the reader's place once it's whole.
  const notes = join(dir, 'Notes.tex')
  mkdirSync(join(dir, 'chapters'), { recursive: true })
  writeFileSync(join(dir, 'chapters/sums.tex'), 'One.\nTwo.\n\\oops three.\n')
  writeFileSync(notes, '\\documentclass{article}\n\\begin{document}\n\\input{chapters/sums}\n\\end{document}\n')
  await page.evaluate(([whole, short]) => {
    const bytes = (b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    window.__texFake.compile = async (source) => ({
      pdf: bytes(source.includes('% short') ? short : whole),
      file: '/build/Notes.tex',
      log: '(/build/Notes.tex (./chapters/sums.tex\n./chapters/sums.tex:3: Undefined control sequence.\nl.3 \\oops\n        three.\n) )',
    })
  }, [blankPdf(8), blankPdf(2)])
  await open(page, notes)
  await active.locator('.tex-pdf [data-page-number="1"]').waitFor()
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('split')
  })
  const pane = active.locator('.pdf-container')
  // Resizing the window at the top of the document must not send a later compile back up there.
  await page.waitForTimeout(500)
  const window0 = page.viewportSize()
  await page.setViewportSize({ width: window0.width, height: window0.height - 60 })
  await page.waitForTimeout(500)
  await pane.evaluate((el) => (el.scrollTop = el.scrollHeight * 0.7))
  await page.waitForTimeout(200)
  const place = await pane.evaluate((el) => el.scrollTop)
  const height = await pane.evaluate((el) => el.scrollHeight)
  await active.locator('.cm-line').first().click()
  await page.keyboard.press('End')
  await page.keyboard.insertText('% short')
  await page.waitForFunction((h) => document.querySelector('.view[data-active=true] .pdf-container').scrollHeight < h / 2, height)
  check('a build that stops early shows what there is', (await pane.evaluate((el) => el.scrollTop)) < place)
  for (let i = 0; i < 7; i++) await page.keyboard.press('Backspace')
  await page.waitForFunction((h) => document.querySelector('.view[data-active=true] .pdf-container').scrollHeight === h, height)
  await page.waitForTimeout(200)
  const back = await pane.evaluate((el) => el.scrollTop)
  check('the preview goes back to the same place once the document is whole', Math.abs(back - place) < 2, `${place} → ${back}`)

  // An error in an included file opens that file at its line.
  await active.locator('.sp-side-item').filter({ hasText: 'sums.tex, line 3' }).click()
  await active.locator('.cm-activeLine').filter({ hasText: 'oops three.' }).waitFor()
  check('an error in an included file opens it at the line', true)

  // An error in the bibliography opens the .bib file, which is text to edit.
  writeFileSync(join(dir, 'refs.bib'), '@book{a,\n  title = {One}\n  year = {1984}\n}\n')
  await page.evaluate(() => {
    window.__texFake.compile = async () => ({ pdf: null, file: '/build/Notes.tex', log: '(/build/Notes.tex)\nrefs.bib:3: I was expecting a comma\n' })
  })
  await open(page, notes)
  await active.getByRole('button', { name: 'Compile now' }).click()
  await active.locator('.sp-side-item').filter({ hasText: 'refs.bib, line 3' }).click()
  await active.locator('.txt-editor .cm-activeLine').filter({ hasText: 'year = {1984}' }).waitFor()
  check('an error in the bibliography opens the .bib file at the line', (await active.locator('.cm-content').getAttribute('spellcheck')) === 'false')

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
  // Its first compile ends while another tab is in front.
  const before = await page.evaluate(() => window.__sources.length)
  await open(page, sums)
  await page.waitForFunction((n) => window.__sources.length > n, before)
  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === path).id)
  }, notes)
  await page.waitForTimeout(1500)
  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === path).id)
  }, sums)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .pdf-container')?.scrollTop > 300)
  check('a chapter opens at its own pages, though its tab was away while it compiled', true)
  await active.locator('.tex-root').filter({ hasText: 'Part of Notes.tex.' }).waitFor()
  check('a chapter compiles its document', (await page.evaluate(() => window.__sources.at(-1))).includes('\\input{chapters/sums}'))
  const details = await active.locator('.sp-side-detail').allInnerTexts()
  check('each error says which file it is in', details.join('|') === 'Line 3|Notes.tex, line 4', details.join('|'))
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('split')
  })
  await active.locator('.cm-line').first().click()
  await page.keyboard.press('End')
  await page.keyboard.type(' \\cite{')
  await page.locator('.tex-complete li').filter({ hasText: 'The TeXbook' }).waitFor()
  check('\\cite lists the bibliography', true)
  await page.keyboard.press('Escape')

  // A tab compiles again when it's shown after another file of its document changed, and only then.
  const show = (path) => page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === path).id)
  }, path)
  await show(notes)
  await page.waitForTimeout(1500)
  const count = await page.evaluate(() => window.__sources.length)
  await show(join(dir, 'refs.bib'))
  await show(notes)
  await page.waitForTimeout(500)
  check('going back to an up-to-date document doesn’t compile it', (await page.evaluate(() => window.__sources.length)) === count)
  await show(join(dir, 'refs.bib'))
  await page.evaluate(() => (window.__stale = true))
  await show(notes)
  await page.waitForFunction((n) => window.__sources.length > n, count)
  check('going back after a file changed compiles it', true)
} catch (err) {
  check('latex previews', false, err.message)
} finally {
  await done(browser, logs)
}
