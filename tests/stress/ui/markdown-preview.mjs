// Regression test for workerized incremental Markdown preview, local image caching,
// cached scroll/outline offsets, and dirty tracking + tab.bytes release in Markdown/Text editors.
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { BASE, launch, lowContrast, open } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-md-preview-'))
const BASE_PNG = Buffer.from(
  '89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de0000000c49444154789c63f8cfc000000301010018dd8db00000000049454e44ae426082',
  'hex',
)
const img0Path = join(dir, 'fig0.png')
const img1Path = join(dir, 'fig1.png')
const img2Path = join(dir, 'fig2.png')
const mdPath = join(dir, 'doc.md')
const txtPath = join(dir, 'notes.txt')

writeFileSync(img0Path, Buffer.concat([BASE_PNG, Buffer.alloc(4096, 1)]))
writeFileSync(img1Path, Buffer.concat([BASE_PNG, Buffer.alloc(4096, 2)]))
writeFileSync(img2Path, Buffer.concat([BASE_PNG, Buffer.alloc(4096, 3)]))

const sections = ['# Top Heading\n\nIntro paragraph.\n']
sections.push(
  `<details title="1 < 2">
<summary>Toggle Details</summary>

Inside details body.

</details>

<details title=folder/>
<summary>Unquoted Slash Details</summary>

## Collapsed Details Heading

Unquoted slash body.

</details>

<script>window.__mdXssRan = true</script>
<style>.md-body { color: red; }</style>
<form action="/evil"><input name="x"></form>
<a href="javascript:window.__mdXssRan=true">bad link</a>
<img src="x" onerror="window.__mdXssRan=true">

![Figure 0](./fig0.png)
`,
)
for (let i = 1; i <= 25; i++) {
  if (i === 3) {
    sections.push('\n<div style="display:none">\n\n## Hidden Heading\n\n</div>\n')
  }
  sections.push(
    `## Section ${i}

Paragraph ${i} with **bold** text and \`inlineCode()\`.

\`\`\`ts
export const value_${i} = ${i} * 2
\`\`\`
`,
  )
}
sections.push('\n![Figure 1](./fig1.png)\n')
writeFileSync(mdPath, sections.join('\n'), 'utf8')
writeFileSync(txtPath, 'First line\nSecond line\n', 'utf8')

const { browser, page, logs } = await launch({ tauri: true })

try {
  await page.goto(BASE, { waitUntil: 'domcontentloaded' })
  await page.waitForSelector('.app', { timeout: 15000 })
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })

  // Instrument read_file calls on local PNGs.
  await page.evaluate(() => {
    window.__pngReads = []
    const internals = window.__TAURI_INTERNALS__
    const orig = internals.invoke.bind(internals)
    internals.invoke = async (cmd, args, opts) => {
      if (cmd === 'read_file' && typeof args?.path === 'string' && args.path.endsWith('.png')) {
        window.__pngReads.push(args.path)
      }
      return orig(cmd, args, opts)
    }
  })

  await open(page, mdPath)
  await page.waitForSelector('.view[data-active="true"] .md-preview .md-body h1', { timeout: 15000 })

  // Switch to split view so source + preview + outline are exercised together.
  await page.locator('.view[data-active="true"] .canvas-bar button[title^="Edit with preview"]').click()
  await page.waitForSelector('.view[data-active="true"] .md-split.mode-split .cm-content', { timeout: 10000 })

  // Code reads in light and dark: in the source, in the Read view's code blocks, and printed, where
  // paper is white whichever is on.
  const codeColors = [...['keyword', 'string', 'number', 'name', 'attr', 'type'].map((name) => `--md-code-${name}`), '--fg-muted', '--md-code']
  for (const mode of ['light', 'dark']) {
    await page.evaluate((mode) => window.__workspace.useWorkspace.getState().setThemeMode(mode), mode)
    assert.deepEqual(await lowContrast(page, codeColors, '--md-paper'), [], `code colors too faint in the source on a ${mode} page`)
    assert.deepEqual(await lowContrast(page, codeColors, '--md-code-bg'), [], `code colors too faint in a ${mode} code block`)
    await page.emulateMedia({ media: 'print' })
    assert.deepEqual(await lowContrast(page, codeColors, '--md-code-bg', 'md-print'), [], `code colors too faint printed from ${mode} mode`)
    await page.emulateMedia({ media: null })
  }

  // Wait for both local PNG images to resolve to blob: URLs.
  await page.waitForFunction(
    () => {
      const imgs = Array.from(document.querySelectorAll('.view[data-active="true"] .md-preview img[data-writan-src$=".png"]'))
      return imgs.length === 2 && imgs.every((i) => i.src.startsWith('blob:'))
    },
    null,
    { timeout: 10000 },
  )

  // Verify releaseTabBytes, multi-block <details>, and XSS sanitization.
  const initialCheck = await page.evaluate(() => {
    const body = document.querySelector('.view[data-active="true"] .md-preview .md-body')
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'md')
    const details = body?.querySelector('details[title="1 < 2"]')
    const unquotedDetails = body?.querySelector('details[title="folder/"]')
    const evilImg = body?.querySelector('img[data-writan-src="x"]')
    const activeOutlineAtTop = document.querySelector('.view[data-active="true"] .outline-item.active .label')?.textContent ?? null
    return {
      tabBytesReleased: tab?.bytes === null,
      detailsHasBody: !!details && details.textContent?.includes('Inside details body.'),
      unquotedDetailsHasBody: !!unquotedDetails && unquotedDetails.textContent?.includes('Unquoted slash body.'),
      activeOutlineAtTop,
      xssRan: !!window.__mdXssRan,
      scriptCount: body?.querySelectorAll('script').length ?? -1,
      styleCount: body?.querySelectorAll('style').length ?? -1,
      formCount: body?.querySelectorAll('form').length ?? -1,
      jsHrefCount: body?.querySelectorAll('a[href^="javascript:"]').length ?? -1,
      evilImgSafe: !!evilImg && !evilImg.hasAttribute('onerror') && evilImg.classList.contains('missing'),
    }
  })
  assert.equal(initialCheck.tabBytesReleased, true, 'disk-backed markdown tab should release tab.bytes')
  assert.equal(initialCheck.detailsHasBody, true, 'multi-block <details title="1 < 2"> should keep inner paragraph inside <details>')
  assert.equal(initialCheck.unquotedDetailsHasBody, true, 'unquoted <details title=folder/> should keep inner body inside <details>')
  assert.notEqual(initialCheck.activeOutlineAtTop, 'Hidden Heading', 'hidden heading must not hijack active outline')
  assert.notEqual(initialCheck.activeOutlineAtTop, 'Collapsed Details Heading', 'heading inside closed <details> must not become active')
  assert.equal(initialCheck.xssRan, false, 'XSS payload must not execute')
  assert.equal(initialCheck.scriptCount, 0, '<script> must be stripped')
  assert.equal(initialCheck.styleCount, 0, '<style> must be stripped')
  assert.equal(initialCheck.formCount, 0, '<form> must be stripped')
  assert.equal(initialCheck.jsHrefCount, 0, 'javascript: href must be stripped')
  assert.equal(initialCheck.evilImgSafe, true, 'non-image src should have onerror stripped and be marked missing')

  // Capture DOM identity and initial data-line of local images, then reset read_file counter.
  const beforeEdit = await page.evaluate(() => {
    window.__pngReads = []
    const imgs = Array.from(document.querySelectorAll('.view[data-active="true"] .md-preview img[data-writan-src$=".png"]'))
    window.__savedImgRefs = imgs
    return {
      srcs: imgs.map((i) => i.src),
      fig0Line: Number(imgs[0].closest('[data-line]')?.getAttribute('data-line') ?? -1),
    }
  })

  // Edit above both images and insert newlines so data-line shifts.
  const cm = page.locator('.view[data-active="true"] .cm-content')
  await cm.locator('.cm-line').filter({ hasText: 'Intro paragraph.' }).click()
  await page.keyboard.press('Home')
  await page.keyboard.type('EDITED_TOP')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')

  // The preview renders on a timer, so a render can include the typed text before the two
  // new lines. Wait for the shifted data-line itself instead of the text plus a fixed delay.
  await page.waitForFunction(
    (expected) => {
      const body = document.querySelector('.view[data-active="true"] .md-preview .md-body')
      const img0 = body?.querySelector('img[data-writan-src$=".png"]')
      return !!body?.textContent?.includes('EDITED_TOP') && Number(img0?.closest('[data-line]')?.getAttribute('data-line') ?? -1) === expected
    },
    beforeEdit.fig0Line + 2,
    { timeout: 10000 },
  )

  const afterEdit = await page.evaluate(() => {
    const imgs = Array.from(document.querySelectorAll('.view[data-active="true"] .md-preview img[data-writan-src$=".png"]'))
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'md')
    return {
      pngReads: [...window.__pngReads],
      sameNodes: imgs.length === 2 && imgs.every((el, idx) => el === window.__savedImgRefs[idx]),
      sameSrcs: imgs.map((i) => i.src),
      fig0Line: Number(imgs[0].closest('[data-line]')?.getAttribute('data-line') ?? -1),
      dirty: !!tab?.dirty,
    }
  })
  assert.deepEqual(afterEdit.pngReads, [], 'editing paragraphs must not re-read local images from disk')
  assert.equal(afterEdit.sameNodes, true, 'untouched local <img> elements must keep DOM identity across edits')
  assert.deepEqual(afterEdit.sameSrcs, beforeEdit.srcs, 'untouched local <img> blob URLs must stay stable')
  assert.equal(afterEdit.fig0Line, beforeEdit.fig0Line + 2, 'data-line must shift when lines are inserted above')
  assert.equal(afterEdit.dirty, true, 'markdown tab must be dirty after edit')

  // Undo back to saved state should clear dirty via savedDoc.eq without needing toString().
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  for (let i = 0; i < 6; i++) {
    const dirty = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'md')?.dirty)
    if (!dirty) break
    await page.keyboard.press(`${mod}+z`)
    await page.waitForTimeout(40)
  }
  const cleanAfterUndo = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'md')?.dirty)
  assert.equal(cleanAfterUndo, false, 'undoing back to saved state must clear dirty flag')

  // Window-focus revalidation: modify fig0.png via fake overlay + stat override; fig1.png stays untouched.
  const updatedBytes = Array.from(Buffer.concat([BASE_PNG, Buffer.alloc(6000, 9)]))
  await page.evaluate(
    ({ p0, bytes }) => {
      window.__pngReads = []
      window.__fake.files.set(p0, new Uint8Array(bytes))
      window.__fake.infoOverride.set(p0, { exists: true, isDir: false, size: bytes.length, modifiedMs: Date.now() + 5000 })
      window.dispatchEvent(new Event('focus'))
    },
    { p0: img0Path, bytes: updatedBytes },
  )

  await page.waitForFunction(
    (oldSrc) => {
      const img0 = document.querySelector('.view[data-active="true"] .md-preview img[data-writan-src="./fig0.png"]')
      return !!img0 && img0.src.startsWith('blob:') && img0.src !== oldSrc
    },
    beforeEdit.srcs[0],
    { timeout: 10000 },
  )
  await page.waitForTimeout(100)
  const afterRevalidate = await page.evaluate((p0) => {
    const img1 = document.querySelector('.view[data-active="true"] .md-preview img[data-writan-src="./fig1.png"]')
    return { pngReads: [...window.__pngReads], img1Src: img1?.src }
  }, img0Path)
  assert.deepEqual(afterRevalidate.pngReads, [img0Path], 'window focus should only re-read the image whose stat changed')
  assert.equal(afterRevalidate.img1Src, beforeEdit.srcs[1], 'unchanged image should keep its blob URL on focus')

  // Mark fig0.png deleted on disk and dispatch focus -> .missing class and src cleared.
  await page.evaluate((p0) => {
    window.__fake.files.delete(p0)
    window.__fake.infoOverride.set(p0, { exists: false, isDir: false, size: 0, modifiedMs: 0 })
    window.dispatchEvent(new Event('focus'))
  }, img0Path)
  await page.waitForFunction(
    () => {
      const img0 = document.querySelector('.view[data-active="true"] .md-preview img[data-writan-src="./fig0.png"]')
      return !!img0 && img0.classList.contains('missing') && !img0.hasAttribute('src')
    },
    null,
    { timeout: 10000 },
  )

  // Split-view scroll sync + outline active-heading update via cached offsets.
  const scrollResult = await page.evaluate(async () => {
    const scroller = document.querySelector('.view[data-active="true"] .md-source .cm-scroller')
    const preview = document.querySelector('.view[data-active="true"] .md-preview')
    const beforeTop = preview.scrollTop
    scroller.scrollTop = Math.floor((scroller.scrollHeight - scroller.clientHeight) * 0.7)
    scroller.dispatchEvent(new Event('scroll'))
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    preview.dispatchEvent(new Event('scroll'))
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    return {
      beforeTop,
      afterTop: preview.scrollTop,
      activeOutline: document.querySelector('.view[data-active="true"] .outline-item.active .label')?.textContent ?? null,
    }
  })
  assert.ok(scrollResult.afterTop > scrollResult.beforeTop + 100, `expected preview to scroll, got ${scrollResult.beforeTop} -> ${scrollResult.afterTop}`)
  assert.ok(scrollResult.activeOutline && scrollResult.activeOutline !== 'Top Heading', `expected active outline heading to advance, got ${scrollResult.activeOutline}`)

  // Align a source heading with CodeMirror's top padding and check its exact preview anchor.
  await page.evaluate(() => {
    const scroller = document.querySelector('.md-source .cm-scroller')
    const heading = [...scroller.querySelectorAll('.cm-line')].find((l) => l.textContent === '## Section 18')
    scroller.scrollTop += heading.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 39
  })
  await page.waitForFunction(() => {
    const preview = document.querySelector('.md-preview')
    const offset = preview.querySelector('#section-18').getBoundingClientRect().top - preview.getBoundingClientRect().top
    return Math.abs(offset - 24) < 2 && document.querySelector('.outline-item.active .label')?.textContent === 'Section 18'
  }, null, { timeout: 5000 })

  // Scroll the preview with the outline closed. Reopening it must use the new position.
  const toggleOutline = () => page.evaluate(() => window.__workspace.useWorkspace.getState().toggleLeft('md'))
  await toggleOutline()
  await page.waitForSelector('.outline-item', { state: 'hidden' })
  const source = page.locator('.md-source .cm-scroller')
  const sourceTop = await source.evaluate((el) => el.scrollTop)
  await page.evaluate(async () => {
    const preview = document.querySelector('.md-preview')
    const heading = preview.querySelector('#section-8')
    preview.scrollTop += heading.getBoundingClientRect().top - preview.getBoundingClientRect().top
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  })
  assert.equal(await source.evaluate((el) => el.scrollTop), sourceTop, 'scrolling the preview moved the source')
  await toggleOutline()
  await page.waitForFunction(() => document.querySelector('.outline-item.active .label')?.textContent === 'Section 8', null, { timeout: 5000 })

  // Printing from source-only mode with a newly added uncached local image must resolve it from disk.
  await page.evaluate(() => {
    const ws = window.__workspace
    const id = ws.useWorkspace.getState().activeId
    ws.useWorkspace.setState((s) => ({ leftOpen: { ...s.leftOpen, md: false } }))
    ws.getEditor(id)?.viewMode?.('write')
  })
  await page.waitForSelector('.view[data-active="true"] .md-split.mode-write .cm-content', { timeout: 5000 })
  await cm.click()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home')
  await page.keyboard.type('<img alt="Figure 2" src="./fig2.png" loading="lazy">\n\n')
  const printImg = await page.evaluate(async () => {
    const origPrint = window.print
    let snapshot = null
    window.print = () => {
      const img = document.querySelector('#print-root img[alt="Figure 2"]')
      snapshot = {
        found: !!img,
        srcIsBlob: !!img?.src.startsWith('blob:'),
        naturalWidth: img?.naturalWidth ?? 0,
      }
    }
    try {
      const ws = window.__workspace
      const id = ws.useWorkspace.getState().activeId
      await ws.getEditor(id)?.print?.()
      window.dispatchEvent(new Event('afterprint'))
    } finally {
      window.print = origPrint
    }
    return snapshot
  })
  assert.equal(printImg?.found, true, 'print output should include newly added image')
  assert.equal(printImg?.srcIsBlob, true, 'print output should resolve uncached local image to blob: URL')
  assert.ok((printImg?.naturalWidth ?? 0) > 0, 'printed local image should load with naturalWidth > 0')

  // Edit an isolated paragraph in a worker-sized document, then change its parsing context.
  const longPath = join(dir, 'long.md')
  writeFileSync(longPath, '# Chapter\n\nBody text\n\nEnd here\n\n' + 'Additional paragraph.\n\n'.repeat(1000))
  await open(page, longPath)
  const article = page.locator('.view[data-active="true"] .md-body')
  await article.locator('p').first().waitFor()
  await page.evaluate(() => {
    const ws = window.__workspace
    ws.getEditor(ws.useWorkspace.getState().activeId).viewMode('split')
  })
  const prepend = async (text, prefix) => {
    await cm.locator('.cm-line').filter({ hasText: text }).first().click({ position: { x: 10, y: 9 } })
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowLeft' : 'Home')
    await page.keyboard.insertText(prefix)
  }
  await prepend('Body text', 'Edited **bold** ')
  await article.locator('p strong').filter({ hasText: 'bold' }).waitFor()
  // The first paragraph's HTML and line are unchanged by the new definition, but the
  // next edit must resolve against it rather than rendering the paragraph in isolation.
  await prepend('End here', '[note]: https://example.com/notes\n\n')
  await article.locator('p[data-line="6"]').filter({ hasText: 'End here' }).waitFor()
  await prepend('Body text', 'Follow [note] ')
  await article.locator('p a[href="https://example.com/notes"]').waitFor()
  await prepend('Body text', '## ')
  await article.locator('h2').filter({ hasText: 'Follow note Edited bold Body text' }).waitFor()

  // Count scans after a height-changing edit. ResizeObserver runs after the
  // frame callback, so wait through the following frame for duplicate work.
  const scans = () => article.evaluate(async (body) => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    const counts = body.scans
    body.scans = { lines: 0, headings: 0 }
    return counts
  })
  await article.evaluate((body) => {
    const query = body.querySelectorAll.bind(body)
    body.querySelectorAll = (selector) => {
      if (body.scans && selector === '[data-line]') body.scans.lines++
      if (body.scans && selector.includes('h1[id]')) body.scans.headings++
      return query(selector)
    }
  })
  await scans()
  await prepend('Body text', 'Closed outline.\n\n')
  await article.locator('p').filter({ hasText: 'Closed outline.' }).waitFor()
  assert.deepEqual(await scans(), { lines: 0, headings: 0 })
  await toggleOutline()
  await page.waitForSelector('.view[data-active="true"] .outline-item.active')
  await scans()
  await prepend('Body text', 'Open outline.\n\n')
  await article.locator('p').filter({ hasText: 'Open outline.' }).waitFor()
  assert.deepEqual(await scans(), { lines: 0, headings: 1 })
  await article.evaluate((body) => { delete body.querySelectorAll })

  // The source and outline repeat the same words. Find must stay inside the preview.
  const findPath = join(dir, 'find.md')
  writeFileSync(findPath, `---
title: Needle
---

# Overview

A **Needle** here and a NEEDLE there.

<details>
<summary>Toggle</summary>

Closed needle.

</details>

<div hidden>Hidden needle</div>
<div style="display:none">Hidden needle</div>

$needle$
`)
  await open(page, findPath)
  await article.locator('[data-tex] svg').waitFor()
  await page.evaluate(() => {
    const ws = window.__workspace
    ws.getEditor(ws.useWorkspace.getState().activeId).viewMode('split')
  })
  await cm.waitFor()
  const bar = page.locator('.view[data-active="true"] .find-bar')
  const input = bar.locator('input')
  const expectCount = async (value) => {
    await page.waitForFunction((value) => document.querySelector('.view[data-active="true"] .find-bar .count')?.textContent === value, value, { timeout: 5000 })
  }
  const selected = () => article.evaluate((el) => {
    const selection = window.getSelection()
    return el.contains(selection.anchorNode) ? selection.toString() : null
  })
  const find = () => page.evaluate(() => {
    const ws = window.__workspace
    ws.getEditor(ws.useWorkspace.getState().activeId).find()
  })
  await find()
  await input.pressSequentially('needle')
  assert.equal(await input.inputValue(), 'needle')
  await expectCount('1 of 3')
  assert.equal(await selected(), 'Needle')
  await input.press('Shift+Enter')
  await expectCount('3 of 3')
  assert.equal(await selected(), 'NEEDLE')
  await bar.locator('button[aria-label^="Next"]').click()
  await expectCount('1 of 3')
  await bar.locator('button[aria-label^="Next"]').click()
  await expectCount('2 of 3')
  assert.equal(await selected(), 'Needle')
  await bar.locator('button[aria-label^="Previous"]').click()
  await expectCount('1 of 3')
  await input.fill('A needle here')
  await expectCount('1 of 1')
  assert.equal(await selected(), 'A Needle here')
  await input.fill('needle')
  await article.locator('summary').click()
  await expectCount('1 of 4')
  await article.locator('summary').click()
  await expectCount('1 of 3')
  await prepend('A **Needle**', 'Needle ')
  await expectCount('1 of 4')
  await bar.locator('button[aria-label^="Close"]').click()
  await prepend('A **Needle**', 'Needle ')
  await article.locator('p').filter({ hasText: 'Needle Needle A' }).waitFor()
  await find()
  await expectCount('1 of 5')

  // Open a plain .txt file and check releaseTabBytes, dirty tracking, and undo-to-clean.
  await open(page, txtPath)
  await page.waitForSelector('.view[data-active="true"] .txt-editor .cm-content', { timeout: 10000 })
  const txtInitial = await page.evaluate(() => {
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'txt')
    return { bytesNull: tab?.bytes === null, dirty: !!tab?.dirty }
  })
  assert.equal(txtInitial.bytesNull, true, 'disk-backed text tab should release tab.bytes')
  assert.equal(txtInitial.dirty, false, 'fresh text tab should be clean')

  await page.locator('.view[data-active="true"] .txt-editor .cm-content').click()
  await page.keyboard.type('hello')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'txt')?.dirty === true, null, { timeout: 5000 })
  await page.keyboard.press(`${mod}+z`)
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'txt')?.dirty === false, null, { timeout: 5000 })

  const pageErrors = logs.filter((l) => l.startsWith('[pageerror]'))
  assert.deepEqual(pageErrors, [], `unexpected page errors: ${pageErrors.join('\n')}`)
  console.log('PASS: markdown-preview')
} finally {
  await browser.close()
  rmSync(dir, { recursive: true, force: true })
}
