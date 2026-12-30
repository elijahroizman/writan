// Part of a cell's text looks different: from the inspector, the keyboard and the formula bar, with undo while typing
// and after, what's saved, and after a crash with the cell still open. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, check, done, settled, shot, crash } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const view = page.locator('.view[data-active="true"]')
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const text = (r, c) => page.evaluate(([r, c]) => window.__sheets.cellText(0, r, c), [r, c])
  const said = (t) => (t.runs ?? []).map((r) => `${r.text}:${Object.entries(r.look).filter(([k]) => !['font', 'size', 'color'].includes(k)).map(([k, v]) => (v === true ? k : v)).join('+')}`).join('|')
  const becomes = async (what, r, c, want) => { const now = await settled(() => text(r, c), (t) => said(t) === want); check(what, said(now) === want, JSON.stringify(now)) }
  const editor = view.locator('.sg-editor')
  const keys = async (...all) => { for (const k of all) await page.keyboard.press(k) }
  const back = async (n) => { for (let i = 0; i < n; i++) await page.keyboard.press('Shift+ArrowLeft') }

  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
  await view.locator('.sg-input').focus()
  await page.keyboard.type('Area in m2')
  await back(1)
  await view.getByRole('button', { name: 'Superscript' }).click()
  await keys('Enter')
  await becomes('letters selected while typing can be raised', 0, 0, 'Area in m:|2:super')

  // Changed in place, with the keyboard.
  await view.locator('.sg-input').focus()
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
  await keys('F2', 'Home')
  for (let i = 0; i < 4; i++) await page.keyboard.press('Shift+ArrowRight')
  await keys('ControlOrMeta+b')
  check('the cell shows it while it’s typed in', (await editor.locator('span').first().evaluate((s) => getComputedStyle(s).fontWeight + s.textContent)) === '700Area')
  check('and so does the inspector', (await view.getByRole('button', { name: /^Bold/ }).getAttribute('class')).includes('active'))
  if (shots) await shot(page, `${shots}/letters.png`)
  await keys('ArrowRight')
  await page.keyboard.type('s')
  await keys('Enter')
  await becomes('what’s typed after a letter looks as it does', 0, 0, 'Areas:bold| in m:|2:super')
  await run({ cmd: 'undo' })
  await becomes('undo takes back all that was typed', 0, 0, 'Area in m:|2:super')
  await run({ cmd: 'redo' })

  // Undo while the cell is open.
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
  await view.locator('.sg-input').focus()
  await keys('F2')
  await page.keyboard.type(' or so')
  await back(2)
  await keys('ControlOrMeta+i', 'ControlOrMeta+z')
  check('undo in the cell takes back a look first', (await editor.textContent()) === 'Areas in m2 or so' && !(await editor.locator('span').last().evaluate((s) => getComputedStyle(s).fontStyle === 'italic')), await editor.innerHTML())
  await keys('ControlOrMeta+z')
  check('and then what was typed', (await editor.textContent()) === 'Areas in m2', await editor.innerHTML())
  await keys('ControlOrMeta+Shift+z')
  check('and redo brings it back', (await editor.textContent()) === 'Areas in m2 or so', await editor.innerHTML())
  await keys('Escape')
  await becomes('Escape leaves the cell as it was', 0, 0, 'Areas:bold| in m:|2:super')

  // From the formula bar, in a color of the theme and another size.
  await run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: 'See the note' })
  await run({ cmd: 'select', sheet: 0, anchor: [1, 0], focus: [1, 0] })
  const bar = view.getByLabel('Cell contents')
  await bar.click()
  await keys('End')
  await page.keyboard.type('s')
  await back(5)
  await view.getByRole('button', { name: 'Color', exact: true }).click()
  await view.getByLabel('Theme colors').first().click()
  await page.getByRole('menuitem', { name: 'Accent 2', exact: true }).click()
  await view.getByRole('textbox', { name: 'Font size' }).fill('8')
  await keys('Enter')
  await bar.focus()
  await keys('Enter')
  const note = await settled(() => text(1, 0), (t) => t.runs)
  check('letters selected in the formula bar change too', note.runs?.length === 2 && note.runs[1].text === 'notes' && note.runs[1].look.size === 8 && note.runs[1].look.color.endsWith('@accent2'), JSON.stringify(note))

  const file = await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))
  const strings = (await Promise.all(Object.keys(file.files).filter((f) => /sharedStrings|sheet1/.test(f)).map((f) => file.file(f).async('string')))).join('')
  check('it’s saved as Excel has it', /<r><t xml:space="preserve">See the <\/t><\/r><r><rPr><rFont val="Calibri"\/><color theme="5"\/><sz val="8"\/><\/rPr><t>notes<\/t><\/r>/.test(strings), strings.slice(0, 1500))

  // The cell is open when it crashes.
  await run({ cmd: 'select', sheet: 0, anchor: [2, 0], focus: [2, 0] })
  await view.locator('.sg-input').focus()
  await page.keyboard.type('H2O')
  await keys('ArrowLeft')
  await back(1)
  await view.getByRole('button', { name: 'Subscript' }).click()
  await crash(page)
  await editor.waitFor()
  await editor.press('Enter')
  await becomes('a crash keeps the cell open with it', 2, 0, 'H:|2:sub|O:')
  await becomes('and what was in the others', 0, 0, 'Areas:bold| in m:|2:super')

  // A look that's taken off again leaves plain text.
  await run({ cmd: 'select', sheet: 0, anchor: [2, 0], focus: [2, 0] })
  await view.locator('.sg-input').focus()
  await keys('F2', 'ControlOrMeta+a')
  await view.getByRole('button', { name: 'Subscript' }).click()
  await view.getByRole('button', { name: 'Subscript' }).click()
  await keys('Enter')
  check('taken off, it’s plain text again', !(await settled(() => text(2, 0), (t) => !t.runs)).runs)
} finally {
  await done(browser, logs)
}
