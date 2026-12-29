// The LaTeX editor: source on the left, the compiled PDF on the right (drawn by Writan's own
// PDF viewer), and the outline, problems and PDF actions in the sidebar. Typing `\` lists the
// commands with what each does (complete.ts). It compiles with the
// system's TeX (context.tex) a few seconds after typing stops (Settings › General sets how many).
// Prose is spell checked with Writan's checker (context.spelling); prose.ts finds it.

import { HighlightStyle, StreamLanguage } from '@codemirror/language'
import { stex } from '@codemirror/legacy-modes/mode/stex'
import { EditorView } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { spellcheck } from '../../lib/cmSpelling'
import { latexAutocomplete } from './complete'
import './latex.css'
import type { Problem } from './log'
import { askingLine, basename, normalize, parseLog, wantedFiles } from './log'
import { guessEngine, magicEngine, outline } from './outline'
import { latexProse } from './prose'
import { mountSourcePreview, sidebarHint, sidebarItem, sidebarSection } from './source-preview'
import type { LatexContext, LatexInstance, PdfView, TexProject, TexStatus } from './types'

const BLANK = `\\documentclass{article}

\\begin{document}

\\end{document}
`

const NEEDS_TEX = 'LaTeX needs TeX to make the PDF. Install it from the sidebar.'

const ENGINES: { id: string; label: string }[] = [
  { id: 'pdflatex', label: 'pdfLaTeX' },
  { id: 'xelatex', label: 'XeLaTeX' },
  { id: 'lualatex', label: 'LuaLaTeX' },
]

const highlight = HighlightStyle.define([
  { tag: tags.tagName, color: 'var(--tex-command)' },
  { tag: tags.keyword, color: 'var(--tex-keyword)' },
  { tag: [tags.bracket, tags.brace], color: 'var(--fg-muted)' },
  { tag: tags.comment, color: 'var(--fg-faint)', fontStyle: 'italic' },
  { tag: [tags.string, tags.special(tags.string)], color: 'var(--tex-string)' },
  { tag: [tags.atom, tags.number], color: 'var(--tex-number)' },
  { tag: [tags.variableName, tags.special(tags.variableName)], color: 'var(--tex-variable)' },
  { tag: tags.invalid, color: 'var(--tex-invalid)' },
])

const el = <K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string) => {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  return node
}

export function mountEditor(element: HTMLElement, context: LatexContext): LatexInstance {
  const tex = context.tex
  let destroyed = false
  let docVersion = 0
  let pdf: Uint8Array | null = null
  let compiling = false
  /** Text waiting to compile once the running compile finishes. */
  let queued: { text: string; version: number; force: boolean } | null = null
  /** Typing happened in source-only view, where nothing compiles; compile when the PDF shows. */
  let stale = false
  let lastCompiled: string | null = null
  let compiledAt = 0
  let problems: Problem[] = []
  /** Failures that aren't in TeX's log (no engine, no PDF made), listed with the problems. */
  let failures: Problem[] = []
  let texStatus: TexStatus | null = null
  /** The document this file is a chapter of, which is what's compiled; null when it's its own. */
  let project: TexProject | null = null
  /** The chapter's place has been looked for in the PDF, once. */
  let placed = false
  /** The tab was shown during a compile, which may have read its files before they changed. */
  let unchecked = false
  let shown = false
  /** The viewer has a PDF, so places in it can be looked up. */
  let viewable = false
  /** Files the last compile needed that TeX doesn't have. */
  let lacking: { files: string[]; installable: boolean } | null = null
  let installing = false
  /** The PDF has been opened in a tab of its own, which each compile then updates. */
  let pdfTab = false

  const kit = mountSourcePreview({
    element,
    context,
    blank: BLANK,
    language: StreamLanguage.define(stex),
    highlight,
    lineNumbers: true,
    extensions: [
      latexAutocomplete(tex?.symbols),
      // Prose is spell checked; commands, math and the names arguments give are left alone.
      context.spelling ? spellcheck(context.spelling, (state, from, to) => latexProse(state.doc.sliceString(0, to), from)) : [],
      EditorView.updateListener.of((update) => {
        if (!update.docChanged) return
        docVersion++
        // Drop any stale queued source and cancel any superseded in-flight compile immediately.
        queued = null
        if (compiling) tex?.cancel?.()
      }),
    ],
    placeholder: '\\documentclass{article} …',
    delay: () => context.previewDelay() * 1000,
    onIdle: (text) => {
      refreshOutline(text)
      // Source-only view makes no PDF to look at, unless there's one open in its own tab.
      if (kit.view === 'write' && !pdfTab) stale = true
      else void compile(text)
    },
  })

  // ── Preview: Writan's PDF viewer, and a line over it when there's no PDF to show.

  const pdfHost = el('div', 'tex-pdf')
  kit.preview.appendChild(pdfHost)
  const pdfView: PdfView = context.createPdfView(pdfHost)
  const empty = el('div', 'tex-empty')
  kit.preview.appendChild(empty)

  function setEmpty(text: string | null) {
    empty.hidden = !text
    empty.textContent = text ?? ''
  }

  // ── Compiling

  const engineFor = (text: string) => {
    const magic = magicEngine(text)
    return magic && ENGINES.some((e) => e.id === magic) ? magic : guessEngine(text)
  }

  const isCancelledCompile = (err: unknown) => {
    if (err instanceof Error && err.name === 'AbortError') return true
    const msg = err instanceof Error ? err.message : String(err)
    return msg === 'TEX_CANCELLED' || msg.includes('TEX_CANCELLED')
  }

  async function compile(text: string, force = false) {
    if (destroyed) return
    if (!force && text === lastCompiled) return
    if (compiling) {
      queued = { text, version: docVersion, force: force || !!queued?.force }
      tex?.cancel?.()
      return
    }
    if (!tex) {
      setEmpty('Writan compiles LaTeX in the app on your Mac or PC. This browser version can edit the source but not make the PDF.')
      return
    }
    compiling = true
    stale = false
    failures = []
    const versionAtStart = docVersion
    updateStatus()
    try {
      // TeX may have been installed since (from Settings, or outside Writan).
      if (force || !texStatus?.installed) texStatus = await tex.status()
      if (destroyed || docVersion !== versionAtStart) return
      if (!texStatus.installed) {
        lacking = null
        setEmpty(pdf ? null : NEEDS_TEX)
        return
      }
      project = (await tex.project?.(text)) ?? null
      if (destroyed || docVersion !== versionAtStart) return
      const source = project?.text ?? text
      refreshEngineMenu(source)
      const engine = engineFor(source)
      if (!texStatus.engines.includes(engine)) {
        failures = [{ severity: 'error', message: `This document asks for ${engineLabel(engine)}, which your TeX doesn’t have.` }]
        return
      }
      // TeX gets the text as UTF-8, whatever the file is saved in. Files it includes are read as they are.
      const recoded = kit.encoding === 'windows-1252' && !/\\(?:input|include|subfile)\b/.test(source)
      const compiled = recoded ? source.replace(/(\\usepackage\s*\[)[^\]]*(\]\s*\{inputenc\})/, '$1utf8$2') : source
      const result = await tex.compile(compiled, { engine, project: project ?? undefined })
      if (destroyed || docVersion !== versionAtStart) return
      lastCompiled = text
      compiledAt = Date.now()
      problems = await Promise.all(
        parseLog(result.log, result.file, source).map(async (p) => {
          // A missing file named in an included file: the line that names it is in there.
          const text = p.file && / not found/.test(p.message) ? await tex.readInput?.(p.file).catch(() => null) : null
          return fromHere(text ? { ...p, line: askingLine(p, text) } : p)
        }),
      )
      if (destroyed) return
      // A new document's body is empty, which makes no pages: nothing has gone wrong yet.
      const empty = !result.pdf && !problems.some((p) => p.severity === 'error') && /no pages of output/i.test(result.log)
      if (empty) {
        // Emptied after a compile: the old PDF goes too, so it isn't shown or saved as this one.
        pdf = null
        pdfHost.style.visibility = 'hidden'
      }
      if (result.pdf) {
        pdf = result.pdf
        setEmpty(null)
        // A copy of the PDF in its own tab follows along; it stops once that tab is closed or edited.
        if (pdfTab) pdfTab = context.updateDocument({ bytes: result.pdf, name: pdfName() })
        await pdfView
          ?.show(result.pdf)
          .then(() => (pdfHost.style.visibility = ''))
          .catch((err) => failures.push({ severity: 'error', message: `Couldn’t show the PDF: ${err instanceof Error ? err.message : String(err)}` }))
        viewable = true
        await placeChapter()
      } else if (!pdf) {
        setEmpty(empty ? 'The PDF shows here once there’s something in the document.' : 'No PDF yet.')
      }
      const wanted = wantedFiles(problems, source)
      const found = wanted.length ? await tex.missingFiles?.(wanted).catch(() => null) : null
      if (destroyed) return
      lacking = found?.files.length ? found : null
      if (!result.pdf && !empty && !problems.some((p) => p.severity === 'error')) failures.push({ severity: 'error', message: 'TeX didn’t make a PDF, and its log doesn’t say why.' })
    } catch (err) {
      if (!isCancelledCompile(err)) {
        // TeX may have been removed since the last compile. The sidebar then offers it again.
        texStatus = await tex.status().catch(() => texStatus)
        if (destroyed) return
        if (texStatus && !texStatus.installed) {
          lacking = null
          setEmpty(pdf ? null : NEEDS_TEX)
        } else failures = [{ severity: 'error', message: err instanceof Error ? err.message : String(err) }]
      }
    } finally {
      compiling = false
      if (failures.length && !pdf && !destroyed) setEmpty('No PDF yet.')
      renderProblems()
      updateStatus()
      if (queued !== null && !destroyed) {
        const next = queued
        queued = null
        if (next.version === docVersion) void compile(next.text, next.force)
      } else if (unchecked && !destroyed) void compileIfStale()
    }
  }

  /** A chapter's problems name it, and the rest its document: turned around to say where from here. */
  function fromHere(problem: Problem): Problem {
    if (!project || !problem.line) return problem
    if (!problem.file) return { ...problem, file: project.path }
    return normalize(problem.file) === normalize(project.file) ? { ...problem, file: undefined } : problem
  }

  const pdfName = () => `${project?.title ?? context.title}.pdf`
  const cursorLine = () => {
    const { doc, selection } = kit.source.state
    return doc.lineAt(selection.main.head).number
  }

  /** The first line of text from the cursor on: a \chapter matches the page TeX finishes before it. */
  const textLine = () => {
    const { doc } = kit.source.state
    const from = cursorLine()
    for (let n = from; n <= Math.min(doc.lines, from + 50); n++) if (/^\s*[^\s\\%]/.test(doc.line(n).text)) return n
    return from
  }

  /** A chapter opens at its own pages, not at the document's first: now, or when its tab is shown. */
  async function placeChapter() {
    if (!project || !viewable || placed || !shown || destroyed) return
    placed = true
    await tex?.showInPdf?.(textLine(), { here: true })
    // Another tab came to the front meanwhile: look again when this one does.
    if (!shown) placed = false
  }

  /** Compiles again if another file of the document changed while this tab was in the background. */
  async function compileIfStale() {
    unchecked = compiling
    if (lastCompiled === null || compiling) return
    const changed = await tex?.stale?.()
    if (destroyed || compiling) return
    // Files that need saving may have changed too.
    if (!changed) return updateStatus()
    if (kit.view === 'write' && !pdfTab) {
      lastCompiled = null
      stale = true
      updateStatus()
    } else void compile(kit.text(), true)
  }

  async function installTex() {
    if (!tex) return
    texStatus = await tex.install()
    updateStatus()
    // texInstalled may have started already.
    if (texStatus.installed && !compiling) void compile(kit.text(), true)
  }

  /** There's a TeX now, and the last compile found none. A hidden tab looks once it's shown. */
  function texInstalled() {
    if (destroyed || compiling || !shown || !texStatus || texStatus.installed) return
    if (kit.view === 'write' && !pdfTab) {
      stale = true
      texStatus = null
      updateStatus()
    } else void compile(kit.text(), true)
  }

  async function installMissing() {
    if (!lacking || !tex?.installFiles || installing) return
    installing = true
    failures = []
    updateStatus()
    renderProblems()
    let installed = false
    try {
      installed = await tex.installFiles(lacking.files)
    } catch (err) {
      failures = [{ severity: 'error', message: err instanceof Error ? err.message : String(err) }]
    }
    installing = false
    if (destroyed) return
    updateStatus()
    renderProblems()
    if (installed) void compile(kit.text(), true)
  }

  const engineLabel = (id: string) => ENGINES.find((e) => e.id === id)?.label ?? id

  // ── Sidebar: the PDF's state and actions, problems, and the outline.

  const sidebar = context.sidebar
  const status = el('div', 'tex-status')
  const rootNote = el('div', 'tex-root')
  const engineSelect = el('select', 'tex-engine')
  const openButton = el('button', 'btn block', 'Open PDF in a new tab')
  const saveButton = el('button', 'btn block', 'Save PDF as…')
  const showButton = el('button', 'btn block', 'Show in PDF')
  const compileButton = el('button', 'btn block', 'Compile now')
  const installButton = el('button', 'btn block primary', 'Install TeX…')
  let problemsBody: HTMLElement | null = null
  let outlineBody: HTMLElement | null = null

  if (sidebar) {
    sidebar.classList.add('tex-sidebar')
    const doc = sidebarSection(sidebar, 'PDF')
    const actions = el('div', 'sp-side-actions')
    const engineRow = el('label', 'tex-engine-row')
    engineRow.append(el('span', undefined, 'Engine'), engineSelect)
    for (const button of [openButton, saveButton, showButton, compileButton, installButton]) button.type = 'button'
    installButton.hidden = true
    actions.append(status, rootNote, engineRow, installButton, showButton, openButton, saveButton, compileButton)
    doc.appendChild(actions)
    problemsBody = sidebarSection(sidebar, 'Problems', { list: true })
    outlineBody = sidebarSection(sidebar, 'Outline', { list: true })

    engineSelect.addEventListener('change', () => setEngine(engineSelect.value))
    openButton.addEventListener('click', () => {
      if (!pdf) return
      context.openDocument({ bytes: pdf, name: pdfName() })
      pdfTab = true
    })
    installButton.addEventListener('click', () => void installTex())
    saveButton.addEventListener('click', () => pdf && void context.saveFile({ bytes: pdf, name: pdfName() }))
    showButton.hidden = !tex?.showInPdf
    showButton.addEventListener('click', async () => {
      const found = await tex?.showInPdf?.(cursorLine())
      if (destroyed) return
      if (found) updateStatus()
      else status.textContent = 'No SyncTeX match. Compile the main document first.'
    })
    compileButton.addEventListener('click', () => void compile(kit.text(), true))
  }

  let lastEngineSig = ''
  /** The engine menu: Automatic, or one written into the document as `% !TEX program`. */
  function refreshEngineMenu(text: string) {
    const magic = magicEngine(text)
    const auto = guessEngine(text)
    const selected = magic && ENGINES.some((e) => e.id === magic) ? magic : ''
    const sig = `${auto}:${selected}:${!!project}`
    if (sig === lastEngineSig) return
    lastEngineSig = sig
    const options = [{ id: '', label: `Automatic (${engineLabel(auto)})` }, ...ENGINES]
    engineSelect.replaceChildren(
      ...options.map((o) => {
        const option = el('option', undefined, o.label)
        option.value = o.id
        return option
      }),
    )
    engineSelect.value = selected
    // The engine is the main document's to choose.
    engineSelect.disabled = !!project
  }

  function setEngine(id: string) {
    const doc = kit.source.state.doc
    const lines = Math.min(doc.lines, 30)
    for (let n = 1; n <= lines; n++) {
      const line = doc.line(n)
      if (/^\s*%\s*!\s*TEX\s+(?:TS-)?program\s*=/i.test(line.text)) {
        // Remove the line with its newline, or rewrite it.
        const change = id ? { from: line.from, to: line.to, insert: `% !TEX program = ${id}` } : { from: line.from, to: Math.min(line.to + 1, doc.length), insert: '' }
        kit.source.dispatch({ changes: change })
        void compile(kit.text())
        return
      }
    }
    if (id) kit.source.dispatch({ changes: { from: 0, insert: `% !TEX program = ${id}\n` } })
    void compile(kit.text())
  }

  function updateStatus() {
    if (!sidebar) return
    const unsaved = tex?.unsaved?.() ?? []
    rootNote.hidden = !project && !unsaved.length
    rootNote.textContent = [project ? `Part of ${basename(project.path)}.` : '', unsaved.length ? `Save ${new Intl.ListFormat('en').format(unsaved)} to see the changes in the PDF.` : ''].join(' ').trim()
    openButton.disabled = saveButton.disabled = !pdf
    compileButton.disabled = compiling
    installButton.hidden = !tex || !texStatus || texStatus.installed
    const errors = [...failures, ...problems].filter((p) => p.severity === 'error').length
    status.textContent = installing
      ? 'Installing…'
      : compiling
      ? 'Compiling…'
      : !tex
        ? 'Can’t compile in the browser.'
        : texStatus && !texStatus.installed
          ? 'TeX isn’t installed.'
          : compiledAt
            ? `Compiled at ${new Date(compiledAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}${errors ? ` · ${errors === 1 ? '1 error' : `${errors} errors`}` : ''}`
            : 'Not compiled yet.'
    status.classList.toggle('busy', compiling || installing)
  }

  /** Offers the packages TeX doesn't have, or says how to get them where Writan can't. */
  function missingRow(): HTMLElement[] {
    if (!lacking) return []
    const names = new Intl.ListFormat('en').format(lacking.files.map((f) => f.replace(/\.sty$/, '')))
    if (!lacking.installable) return [sidebarHint(`Your TeX doesn’t have ${names}. Install ${lacking.files.length > 1 ? 'them' : 'it'} with the package manager your TeX came from, then choose Compile now.`)]
    const button = el('button', 'btn block primary tex-missing', installing ? `Installing ${names}…` : `Install ${names}…`)
    button.type = 'button'
    button.disabled = installing
    button.addEventListener('click', () => void installMissing())
    return [button]
  }

  function renderProblems() {
    if (!problemsBody) return
    const all = [...failures, ...problems]
    if (!all.length) {
      problemsBody.replaceChildren(sidebarHint(compiledAt ? 'No errors or warnings.' : 'Errors and warnings show here after a compile.'))
      return
    }
    problemsBody.replaceChildren(
      ...missingRow(),
      ...all.slice(0, 200).map((p) =>
        sidebarItem(p.message, {
          tone: p.severity,
          detail: p.file ? basename(p.file) + (p.line ? `, line ${p.line}` : '') : p.line ? `Line ${p.line}` : undefined,
          onClick: () => {
            if (!p.line) return
            if (p.file) void tex?.openInput?.(p.file, p.line)
            else kit.goToLine(p.line)
          },
        }),
      ),
    )
  }

  let outlineTimer = 0
  let lastOutlineDoc: unknown = null
  let lastOutlineSig = ''
  function refreshOutline(text?: string) {
    window.clearTimeout(outlineTimer)
    const doc = kit.source.state.doc
    if (text === undefined && doc === lastOutlineDoc) return
    lastOutlineDoc = doc
    const source = text ?? kit.text()
    if (!project) refreshEngineMenu(source)
    if (!outlineBody) return
    const headings = outline(source)
    const sig = headings.map((h) => `${h.level}:${h.line}:${h.title}`).join('\n')
    if (sig === lastOutlineSig && outlineBody.childElementCount > 0) return
    lastOutlineSig = sig
    if (!headings.length) {
      outlineBody.replaceChildren(sidebarHint('Sections will appear here as an outline.'))
      return
    }
    const top = Math.min(...headings.map((h) => h.level))
    outlineBody.replaceChildren(...headings.map((h) => sidebarItem(h.title, { indent: h.level - top, onClick: () => kit.goToLine(h.line) })))
  }

  // The outline follows typing sooner than the PDF does, skipping scans when the document didn't change.
  kit.source.dom.addEventListener('keyup', () => {
    if (kit.source.state.doc === lastOutlineDoc) return
    window.clearTimeout(outlineTimer)
    outlineTimer = window.setTimeout(() => refreshOutline(), 400)
  })

  refreshOutline(kit.text())
  renderProblems()
  updateStatus()
  setEmpty(tex ? 'Compiling…' : null)

  return {
    getBytes: async () => kit.getBytes(),
    setView(view) {
      kit.setView(view)
      showButton.disabled = view === 'read'
      if (view !== 'write' && stale) void compile(kit.text())
    },
    setActive(active) {
      shown = active
      if (!active) return
      void placeChapter()
      void compileIfStale()
      texInstalled()
    },
    texInstalled,
    markSaved() {
      if (tex?.unsaved?.().length) void compile(kit.text(), true)
    },
    goToLine: (line) => kit.goToLine(line),
    find: () => kit.find(),
    replace: () => kit.replace(),
    zoom: (direction) => pdfView.zoom(direction),
    destroy() {
      destroyed = true
      tex?.cancel?.()
      window.clearTimeout(outlineTimer)
      pdfView.destroy()
      kit.destroy()
      sidebar?.replaceChildren()
    },
  }
}
