// End-to-end tests for incremental dirty-paragraph Word spellcheck:
// - edits use spellDelta/patchMarks with zero full-document paragraphs() calls
// - waiting word stays hidden while typing and reveals when the caret leaves it
// - paragraph splits, merges, undo, redo, and Learn/Ignore keep marks accurate
// node tests/stress/ui/word-spelling.mjs
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({
  init: () => {
    window.__learned = []
    window.__spellFake = {
      async check(words) {
        return words.filter((w) => /^zzq/i.test(w))
      },
      async suggest(word) {
        return [`fixed_${word}`]
      },
      async learn(word) {
        window.__learned.push(word)
      },
    }
  },
})

try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector('.docx-viewport .docx-page')
  await page.waitForFunction(() => !!window.__docxEditor)

  // Seed 6 paragraphs with known typos and wait for initial spelling pass.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'insertText', text: 'first zzqone line' })
    ed.run({ cmd: 'enter' })
    ed.run({ cmd: 'insertText', text: 'second clean line' })
    ed.run({ cmd: 'enter' })
    ed.run({ cmd: 'insertText', text: 'third zzqthree line' })
    ed.run({ cmd: 'enter' })
    ed.run({ cmd: 'insertText', text: 'fourth zzqfour line' })
    ed.run({ cmd: 'move', to: 'docStart', extend: false })
  })

  await page.waitForFunction(() => (window.__docxEditor?.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0) === 3)
  check('initial 3 misspelled words are underlined', true)

  // Instrument WASM doc methods so edits prove zero whole-doc paragraphs() round-trips.
  await page.evaluate(() => {
    const proto = Object.getPrototypeOf(window.__docxEditor.doc)
    window.__spellCounts = { paragraphs: 0, spellDelta: 0, patchMarks: 0, setMarks: 0, patchMarksItems: 0 }
    const origParagraphs = proto.paragraphs
    proto.paragraphs = function () {
      window.__spellCounts.paragraphs++
      return origParagraphs.call(this)
    }
    const origSpellDelta = proto.spellDelta
    proto.spellDelta = function () {
      window.__spellCounts.spellDelta++
      return origSpellDelta.call(this)
    }
    const origCommand = proto.command
    proto.command = function (cmdStr) {
      const parsed = JSON.parse(cmdStr)
      if (parsed.set === 'spelling') {
        if (parsed.cmd === 'patchMarks') {
          window.__spellCounts.patchMarks++
          window.__spellCounts.patchMarksItems += parsed.marks.length
        } else if (parsed.cmd === 'setMarks') {
          window.__spellCounts.setMarks++
        }
      }
      return origCommand.call(this, cmdStr)
    }
  })

  // 1. Edit paragraph 1 (currently clean) to insert a misspelled word + space.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
    ed.run({ cmd: 'insertText', text: 'zzqtwo ' })
  })
  await page.waitForFunction(() => (window.__docxEditor?.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0) === 4)

  const afterInsert = await page.evaluate(() => ({ ...window.__spellCounts }))
  check('incremental edit never calls doc.paragraphs()', afterInsert.paragraphs === 0, JSON.stringify(afterInsert))
  check('incremental edit uses patchMarks with only the 1 new mark', afterInsert.patchMarks === 1 && afterInsert.patchMarksItems === 1 && afterInsert.setMarks === 0, JSON.stringify(afterInsert))

  // 2. Typing a misspelled word at the end of a paragraph without trailing space holds it as waiting until caret leaves.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'move', to: 'lineEnd', extend: false })
    ed.run({ cmd: 'insertText', text: ' zzqtyping' })
  })
  await page.waitForTimeout(550)
  const whileTyping = await page.evaluate(() => window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0)
  check('word under caret waits until caret leaves it', whileTyping === 4, `marks=${whileTyping}`)

  // Move caret to docStart -> waiting word reveals immediately without paragraphs().
  await page.evaluate(() => {
    window.__docxEditor.run({ cmd: 'move', to: 'docStart', extend: false })
  })
  await page.waitForFunction(() => (window.__docxEditor?.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0) === 5)
  check('waiting word reveals when caret leaves it', true)

  // 3. Paragraph split (Enter) and merge (Backspace) + Undo/Redo keep mark counts exact.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'select', anchor: [[0], 5], focus: [[0], 5] })
    ed.run({ cmd: 'enter' })
  })
  await page.waitForTimeout(550)
  const afterSplit = await page.evaluate(() => window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0)
  check('marks survive paragraph split', afterSplit === 5, `marks=${afterSplit}`)

  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
    ed.run({ cmd: 'backspace', word: false })
  })
  await page.waitForTimeout(550)
  const afterMerge = await page.evaluate(() => window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0)
  check('marks survive paragraph merge', afterMerge === 5, `marks=${afterMerge}`)

  // Undo merge and undo split; marks stay consistent and paragraphs() is still 0.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'undo' })
    ed.run({ cmd: 'undo' })
  })
  await page.waitForTimeout(550)
  const afterUndo = await page.evaluate(() => ({
    marks: window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0,
    counts: { ...window.__spellCounts },
  }))
  check('marks stay exact across undo with zero paragraphs() calls', afterUndo.marks === 5 && afterUndo.counts.paragraphs === 0, JSON.stringify(afterUndo))

  // 4. Right-click a misspelled word -> Learn Spelling removes it immediately and calls learn().
  const squiggle = page.locator('.view[data-active=true] .wp-squiggle').first()
  await squiggle.waitFor()
  const box = await squiggle.boundingBox()
  check('first squiggle has visible bounding box', !!box && box.width > 5, JSON.stringify(box))
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { button: 'right' })
  const learnItem = page.locator('button', { hasText: 'Learn Spelling' })
  await learnItem.waitFor()
  await learnItem.click()
  await page.waitForFunction(() => (window.__docxEditor?.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0) === 4)
  const afterLearn = await page.evaluate(() => ({
    learned: window.__learned,
    paragraphs: window.__spellCounts.paragraphs,
  }))
  check('Learn Spelling removes the mark and invokes backend.learn without full rescan', afterLearn.learned.length === 1 && afterLearn.paragraphs === 0, JSON.stringify(afterLearn))

  // 5. Regression (S4): waiting typo still reveals when caret moves during another block's edit debounce.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
    ed.run({ cmd: 'move', to: 'lineEnd', extend: false })
    ed.run({ cmd: 'insertText', text: ' zzqwaitother' })
  })
  await page.waitForTimeout(550)
  const beforeOtherEdit = await page.evaluate(() => window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0)
  await page.evaluate(() => {
    const ed = window.__docxEditor
    // Edit a clean block (produces no spelling patch) while also moving caret off zzqwaitother.
    ed.run({ cmd: 'select', anchor: [[3], 0], focus: [[3], 0] })
    ed.run({ cmd: 'insertText', text: 'clean ' })
  })
  await page.waitForFunction(
    (expected) => (window.__docxEditor?.overlay.marks?.filter((m) => m[5] === 'spelling').length ?? 0) === expected,
    beforeOtherEdit + 1,
  )
  check('waiting typo reveals even when another block edit produces no patch', true)

  // 6. Regression (S1): pasting >2,000 typos across blocks never exceeds 2,000 marks in Rust.
  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'selectAll' })
    const block0 = Array.from({ length: 2000 }, (_, i) => `zzqcap${String.fromCharCode(97 + (i % 26))}`).join(' ')
    ed.run({ cmd: 'paste', text: `${block0}\nzzqoverflow ` })
  })
  await page.waitForTimeout(700)
  const capCheck = await page.evaluate(() => {
    const spellingRects = window.__docxEditor.overlay.marks?.filter((m) => m[5] === 'spelling') ?? []
    const uniqueIds = new Set(spellingRects.map((m) => m[6]))
    return { uniqueIds: uniqueIds.size }
  })
  check('single large paste never exceeds 2,000 marks in Rust', capCheck.uniqueIds === 2000, JSON.stringify(capCheck))

  check('no console or page errors', logs.length === 0, logs.join('; '))
  await done(browser, logs)
} catch (err) {
  await browser.close().catch(() => {})
  throw err
}
