// The inspector's tabs that Settings › Labs turns on: which blocks each has, the menu for them, when it changes tab by
// itself, and that both sidebars keep what was chosen for them.
// node tests/stress/ui/tabbed-sidebars.mjs   (ENGINE=webkit for WebKit)
import { check, done, inspectorTab, launch, settled, start } from './harness.mjs'

// The window as it first opens (src-tauri/tauri.conf.json).
const { browser, page, logs } = await launch({ defaultBlocks: true, viewport: { width: 1320, height: 860 } })
await start(page)
await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
const pane = page.locator('.view[data-active=true] .pane.right')
const item = (name) => page.getByRole('menuitemcheckbox', { name, exact: true })
const titles = () => pane.locator('.section-title').allTextContents().then((all) => all.map((t) => t.trim()).join())
const becomes = async (what, expected) => {
  const now = await settled(titles, (t) => t === expected)
  check(what, now === expected, now)
}
/** Turns the switch for them, with the document open. */
const turn = async () => {
  await page.evaluate(() => window.__workspace && document.activeElement?.blur())
  await page.keyboard.press('Control+,')
  await page.getByRole('button', { name: 'Labs', exact: true }).click()
  await page.getByRole('switch', { name: 'Tabs in the inspector' }).click()
  await page.keyboard.press('Escape')
}

const classic = 'Text,Paragraph,Insert,References,Comments'
await becomes('there are no tabs at first', classic)
check('nor buttons for them', (await pane.getByRole('tab').count()) === 0)
await turn()
await becomes('Labs turns them on in a document that’s open', 'Text,Paragraph,Insert')

// Its menu has what there is now, the blocks that show above the hidden ones.
const listed = () => page.getByRole('menuitemcheckbox').evaluateAll((all) => all.map((el) => `${el.textContent}${el.getAttribute('aria-checked') === 'true' ? '' : ' (off)'}`).join())
await pane.getByText('Paragraph').click({ button: 'right' })
check('the menu lists what shows, then what’s hidden', (await listed()) === 'Text,Paragraph,Insert,Caps and letter spacing (off),Indents and spacing (off)', await listed())
await page.keyboard.press('Escape')
await pane.getByRole('button', { name: 'Table', exact: true }).click()
await pane.getByRole('button', { name: /^2 ?(×|x|by) ?2/i }).first().click()
await pane.locator('.section-title', { hasText: /^Table$/ }).waitFor()
await pane.getByText('Paragraph').click({ button: 'right' })
check('and in a table, what’s for a table', (await listed()).includes('Table,') && (await listed()).includes('Table options (off)'), await listed())
await page.keyboard.press('Escape')

// The tabs open the menu too, and it has only what's selected.
await pane.getByRole('tab', { name: 'Edit' }).click({ button: 'right' })
check('right-clicking a tab opens the menu', (await page.getByRole('menuitemcheckbox').count()) > 0)
await page.keyboard.press('Escape')
await pane.getByRole('button', { name: 'Show or hide blocks' }).click()
check('and so does the button beside them', (await page.getByRole('menuitemcheckbox').count()) > 0)
await page.keyboard.press('Escape')

// Its tabs stay where they're put, except for something that goes on in Edit, such as a header.
const onTab = () => pane.locator('[role=tab][aria-selected=true]').textContent()
await inspectorTab(page, 'Document')
await page.evaluate(() => window.__docxEditor.run({ cmd: 'move', to: 'docEnd', extend: false }))
check('Document stays when the selection changes', (await onTab()) === 'Document')
await pane.getByRole('button', { name: 'Header', exact: true }).click()
await pane.getByRole('button', { name: 'Done' }).waitFor()
check('and the document keeps the keyboard', await page.evaluate(() => !document.activeElement?.closest('.pane')))
check('opening a header goes to its controls', (await onTab()) === 'Edit')

// A block turned on in Edit fits too.
await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
await pane.getByText('Paragraph').click({ button: 'right' })
await item('Indents and spacing').click()
await pane.getByText('Special', { exact: true }).waitFor()
const over = await pane.locator('.sidebar-scroll').evaluate((el) => el.scrollHeight - el.clientHeight)
check('Edit has room for Indents and spacing', over <= 0, String(over))
await page.getByRole('menuitem', { name: 'Reset to default' }).click()
await page.keyboard.press('Escape')

// At first neither tab scrolls, and none has a collapsed block.
for (const kind of ['docx', 'pptx', 'xlsx']) {
  await page.evaluate((kind) => window.__workspace.useWorkspace.getState().newDocument(kind), kind)
  await page.waitForSelector(`.view[data-active=true] .sidebar-scroll[data-editor=${kind}] .section`)
  await pane.locator('.section-title', { hasText: { docx: /^Insert$/, pptx: /^Transition$/, xlsx: /^Insert$/ }[kind] }).waitFor()
  for (const name of await pane.getByRole('tab').allTextContents()) {
    await inspectorTab(page, name)
    if (name === 'Edit' && kind === 'pptx') await pane.getByText('Background').waitFor()
    if (name === 'Document') await pane.locator('.section-title', { hasText: /^Check$/ }).waitFor()
    const { room, collapsed } = await pane.locator('.sidebar-scroll').evaluate((el) => {
      const blocks = [...el.querySelectorAll('.section')]
      return { room: Math.round(el.getBoundingClientRect().bottom - blocks.at(-1).getBoundingClientRect().bottom), collapsed: el.querySelectorAll('.section.collapsed').length }
    })
    check(`${kind}: ${name} fits the window as it first opens`, room >= 0 && !collapsed, JSON.stringify({ room, collapsed }))
  }
}

// What was chosen without tabs stays, and what’s chosen with them is separate.
await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
await inspectorTab(page, 'Edit')
await pane.getByText('Paragraph').click({ button: 'right' })
await item('Insert').click()
await page.keyboard.press('Escape')
await becomes('a block can be hidden', 'Text,Paragraph')
await turn()
await becomes('turning them off brings the sidebar without tabs back', classic)
check('with no tabs left', (await pane.getByRole('tab').count()) === 0)
await page.reload()
await start(page)
await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
await becomes('also after a restart', classic)
await turn()
await becomes('and turning them on again keeps what was hidden there', 'Text,Paragraph')

await done(browser, logs)
