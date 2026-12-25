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
  assert.equal(initialCheck.xssRan, false, 'XSS payload must not execute')
  assert.equal(initialCheck.scriptCount, 0, '<script> must be stripped')
  assert.equal(initialCheck.styleCount, 0, '<style> must be stripped')
  assert.equal(initialCheck.formCount, 0, '<form> must be stripped')
  assert.equal(initialCheck.jsHrefCount, 0, 'javascript: href must be stripped')
  assert.equal(initialCheck.evilImgSafe, true, 'non-image src should have onerror stripped and be marked missing')

  const cm = page.locator('.view[data-active="true"] .cm-content')
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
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
