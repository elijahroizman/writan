// Regression checks for Word viewport page counter, Windows default-app settings, and
// clickable "Save to enable autosave" status messaging.
// node tests/stress/ui/ux-regressions.mjs
import { fileURLToPath } from 'node:url'
import { inspectorTab, launch, start, open, tabs, check, done } from './harness.mjs'

// ── 1 & 4: Word viewport page counter + untitled autosave chip
{
  const { browser, page, logs } = await launch()
  await start(page)

  // Create a new untitled Word document.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector('.docx-viewport .docx-page')
  await page.waitForFunction(() => !!window.__docxEditor)

  // Priority 4: untitled doc displays clickable "Save to enable autosave" button.
  const chipBtn = page.locator('button.autosave-chip')
  await chipBtn.waitFor()

  // Priority 4: clicking "Save to enable autosave" initiates Save.
  await page.evaluate(() => {
    window.__fake.savePath = '/tmp/writan-ux-regression.docx'
  })
  await chipBtn.click()
  await page.waitForFunction(() => window.__fake.writes.some((w) => w.path === '/tmp/writan-ux-regression.docx'))
  const afterSaveTabs = await tabs(page)
  check('clicking autosave chip triggers Save and sets path', afterSaveTabs.some((t) => t.path === '/tmp/writan-ux-regression.docx' && !t.dirty), JSON.stringify(afterSaveTabs))
  check('save button disappears once file is saved', (await page.locator('button.autosave-chip').count()) === 0)

  await done(browser, logs)
}

// ── 2: Windows default-app settings (normal + partial unknown + detection failure)
{
  const { browser, page, logs } = await launch({
    init: () => {
      Object.defineProperty(navigator, 'platform', { value: 'Win32', configurable: true })
      const origInvoke = window.__TAURI_INTERNALS__.invoke
      window.__defaultAppsMock = {
        mode: 'normal',
        setCalls: [],
      }
      window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
        if (cmd === 'default_apps') {
          const mode = window.__defaultAppsMock.mode
          if (mode === 'error') throw new Error('Registry access denied')
          if (mode === 'unknown') return args.exts.map((ext) => ({ ext, isDefault: null }))
          // Simulate Windows where xlsm and tsv are unregistered secondary extensions (null)
          // and docx is already default.
          return args.exts.map((ext) => ({
            ext,
            isDefault: ext === 'xlsm' || ext === 'tsv' ? null : ext === 'docx',
          }))
        }
        if (cmd === 'set_default_apps') {
          window.__defaultAppsMock.setCalls.push(args.exts)
          return { openedSettings: true }
        }
        return origInvoke(cmd, args, opts)
      }
    },
  })
  await start(page)

  // Open Settings -> General
  await page.keyboard.press('Control+,')
  await page.waitForSelector('.settings .default-apps')

  // Normal mode: docx shows "Opens in Writan"; xlsx & csv (with null xlsm/tsv) are enabled, not disabled!
  await page.waitForFunction(() => document.querySelectorAll('.default-app button').length > 0 && !document.querySelector('.default-app button:disabled'))
  const normalSummary = await page.evaluate(() =>
    Array.from(document.querySelectorAll('.default-app')).map((row) => ({
      name: row.querySelector('.default-app-name')?.textContent?.trim(),
      status: row.querySelector('button') ? (row.querySelector('button').disabled ? 'disabled' : 'enabled') : row.querySelector(':scope > .faint')?.textContent?.trim(),
    })),
  )
  check(
    'Windows normal detection enables Excel/CSV buttons despite unregistered secondary extensions and marks Word default',
    normalSummary.some((r) => r.name?.startsWith('Word Document') && r.status === 'Opens in Writan') &&
      normalSummary.some((r) => r.name?.startsWith('Excel Workbook') && r.status === 'enabled') &&
      normalSummary.some((r) => r.name?.startsWith('CSV File') && r.status === 'enabled') &&
      normalSummary.every((r) => r.status !== 'disabled'),
    JSON.stringify(normalSummary),
  )

  // Detection failure mode: close and reopen Settings with default_apps throwing an error.
  await page.keyboard.press('Escape')
  await page.waitForSelector('.settings', { state: 'detached' })
  await page.evaluate(() => {
    window.__defaultAppsMock.mode = 'error'
    window.__defaultAppsMock.setCalls = []
  })
  await page.keyboard.press('Control+,')
  await page.waitForSelector('.settings .default-apps')
  const alert = page.locator('.settings [role="alert"]')
  await alert.waitFor()
  const alertText = (await alert.textContent())?.trim() ?? ''
  check('detection failure shows clear error message', alertText.includes('Couldn’t check current default apps') && alertText.includes('Registry access denied'), alertText)

  const shortcutBtn = page.getByRole('button', { name: 'Open Windows Default Apps' })
  await shortcutBtn.waitFor()
  const disabledButtonsOnError = await page.locator('.default-app button:disabled').count()
  check('Make default buttons are not permanently disabled when detection fails', disabledButtonsOnError === 0, String(disabledButtonsOnError))

  await shortcutBtn.click()
  await page.waitForFunction(() => window.__defaultAppsMock.setCalls.length === 1)
  const callsAfterShortcut = await page.evaluate(() => window.__defaultAppsMock.setCalls.length)
  check('Open Windows Default Apps shortcut invokes set_default_apps', callsAfterShortcut === 1, String(callsAfterShortcut))

  // All-unknown mode: close and reopen Settings with default_apps returning null for every extension.
  await page.keyboard.press('Escape')
  await page.waitForSelector('.settings', { state: 'detached' })
  await page.evaluate(() => {
    window.__defaultAppsMock.mode = 'unknown'
    window.__defaultAppsMock.setCalls = []
  })
  await page.keyboard.press('Control+,')
  await page.waitForSelector('.settings .default-apps')
  await page.getByRole('button', { name: 'Open Windows Default Apps' }).waitFor()
  const disabledOnUnknown = await page.locator('.default-app button:disabled').count()
  check('Make default buttons remain enabled and shortcut appears when status is unknown', disabledOnUnknown === 0, String(disabledOnUnknown))

  await done(browser, logs)
}

// ── 3: Customise sidebars (hide, pointer drag & keyboard reorder, survive reload, restore defaults, right-click)
{
  // The window as it first opens (src-tauri/tauri.conf.json).
  const { browser, page, logs } = await launch({ defaultBlocks: true, viewport: { width: 1320, height: 860 } })
  await start(page)

  const openDocx = async () => {
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
    await page.waitForSelector('.view[data-active=true] .docx-viewport .docx-page')
    await page.waitForSelector('.view[data-active=true] .pane.right .section-title')
  }
  const inspectorTitles = () =>
    page.evaluate(() =>
      Array.from(document.querySelectorAll('.view[data-active=true] .pane.right .section .section-title')).map((el) => el.textContent?.trim() ?? ''),
    )

  await openDocx()
  const initialTitles = await inspectorTitles()
  check(
    'Word inspector starts with its main blocks in the default order',
    JSON.stringify(initialTitles) === JSON.stringify(['Text', 'Paragraph', 'Insert']),
    JSON.stringify(initialTitles),
  )

  // The inspector's own menu opens Settings -> Sidebars.
  await page.locator('.view[data-active=true] .pane.right').getByText('Paragraph').click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Reorder…' }).click()
  await page.waitForSelector('.sidebar-blocks-list')

  // Active Word document pre-selects the Word tab.
  const wordTabSelected = await page.locator('.sidebar-kinds [role="tab"]', { hasText: 'Word' }).getAttribute('aria-selected')
  check('Sidebars page opens on active document kind (Word)', wordTabSelected === 'true', String(wordTabSelected))

  const shownIds = () =>
    page.evaluate(() =>
      Array.from(document.querySelectorAll('.sidebar-block-row:not(.off)')).map((el) => el.getAttribute('data-block-row')),
    )
  const resetKindBtn = page.getByRole('button', { name: 'Reset to default' })
  check('Reset to default is disabled when Word is at defaults', await resetKindBtn.isDisabled())

  // Hide Paragraph via its switch.
  await page.getByRole('switch', { name: 'Show Paragraph' }).click()

  // Pointer drag Insert above Text.
  const insertHandle = page.getByRole('button', { name: 'Reorder Insert' })
  const textRow = page.locator('[data-block-row="text"]')
  const fromBox = await insertHandle.boundingBox()
  const toBox = await textRow.boundingBox()
  await page.mouse.move(fromBox.x + fromBox.width / 2, fromBox.y + fromBox.height / 2)
  await page.mouse.down()
  await page.mouse.move(toBox.x + toBox.width / 2, toBox.y + 4, { steps: 10 })
  await page.mouse.up()

  // Keyboard reorder: move Table to the end of its tab.
  await page.getByRole('button', { name: 'Reorder Table', exact: true }).focus()
  await page.keyboard.press('End')

  const livePreview = await shownIds()
  check(
    'Sidebars list reflects hidden and reordered blocks live',
    JSON.stringify(livePreview) === JSON.stringify(['insert', 'text', 'image', 'alt-text', 'header-footer', 'equation', 'comments', 'linked-excel', 'table', 'page', 'restriction', 'references', 'check']),
    JSON.stringify(livePreview),
  )
  check('Reset to default is enabled after changing Word', !(await resetKindBtn.isDisabled()))

  // Close Settings and check the Word inspector.
  await page.keyboard.press('Escape')
  await page.waitForSelector('.settings', { state: 'detached' })

  const updatedTitles = await inspectorTitles()
  check(
    'Word inspector hides Paragraph and applies reordered blocks',
    JSON.stringify(updatedTitles) === JSON.stringify(['Insert', 'Text']),
    JSON.stringify(updatedTitles),
  )

  // Reload the page and verify persistence.
  await page.reload()
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
  await openDocx()
  const reloadedTitles = await inspectorTitles()
  check(
    'sidebar customisation survives reload',
    JSON.stringify(reloadedTitles) === JSON.stringify(['Insert', 'Text']),
    JSON.stringify(reloadedTitles),
  )

  // Reset to default resets only the selected document type, leaving other kinds customised.
  await page.keyboard.press('Control+,')
  await page.waitForSelector('.settings')
  await page.locator('.settings-nav-item', { hasText: 'Sidebars' }).click()
  await page.waitForSelector('.sidebar-blocks-list')

  await page.locator('.sidebar-kinds [role="tab"]', { hasText: 'Excel' }).click()
  await page.getByRole('switch', { name: 'Show Cells' }).click()
  await page.locator('.sidebar-kinds [role="tab"]', { hasText: 'Word' }).click()
  await page.getByRole('button', { name: 'Reset to default' }).click()

  const resetWordPreview = await shownIds()
  check(
    'Reset to default restores Word order and visibility',
    JSON.stringify(resetWordPreview) === JSON.stringify(['text', 'image', 'alt-text', 'paragraph', 'header-footer', 'equation', 'table', 'insert', 'comments', 'linked-excel', 'page', 'restriction', 'references', 'check']),
    JSON.stringify(resetWordPreview),
  )
  check('Reset to default disables after resetting Word', await page.getByRole('button', { name: 'Reset to default' }).isDisabled())

  // Excel keeps its change and the header Restore defaults stays enabled until the whole page is restored.
  await page.locator('.sidebar-kinds [role="tab"]', { hasText: 'Excel' }).click()
  const excelCellsChecked = await page.getByRole('switch', { name: 'Show Cells' }).getAttribute('aria-checked')
  check('Reset to default on Word leaves Excel untouched', excelCellsChecked === 'false', String(excelCellsChecked))

  await page.getByRole('button', { name: 'Restore defaults' }).click()
  await page.getByRole('button', { name: 'Restore', exact: true }).click()
  const excelCellsRestored = await page.getByRole('switch', { name: 'Show Cells' }).getAttribute('aria-checked')
  check('header Restore defaults restores all document kinds', excelCellsRestored === 'true', String(excelCellsRestored))
  await page.keyboard.press('Escape')
  await page.waitForSelector('.settings', { state: 'detached' })

  const restoredTitles = await inspectorTitles()
  check(
    'Restore defaults on Sidebars restores original order and visibility',
    JSON.stringify(restoredTitles) === JSON.stringify(['Text', 'Paragraph', 'Insert']),
    JSON.stringify(restoredTitles),
  )

  // Right-clicking the inspector shows and hides blocks, one after another.
  const pane = page.locator('.view[data-active=true] .pane.right')
  const item = (name) => page.getByRole('menuitemcheckbox', { name, exact: true })
  await pane.getByText('Paragraph').click({ button: 'right' })
  await item('Insert').click()
  await item('Indents and spacing').click()
  check('the inspector’s menu shows and hides blocks and stays open', (await item('Indents and spacing').getAttribute('aria-checked')) === 'true' && (await item('Insert').getAttribute('aria-checked')) === 'false')
  const chosen = await inspectorTitles()
  check('the inspector follows its menu', JSON.stringify(chosen) === JSON.stringify(['Text', 'Paragraph', 'Indents and spacing']), JSON.stringify(chosen))
  await page.getByRole('menuitem', { name: 'Reset to default' }).click()
  const resetTitles = await inspectorTitles()
  check('its Reset to default brings the main blocks back', JSON.stringify(resetTitles) === JSON.stringify(['Text', 'Paragraph', 'Insert']), JSON.stringify(resetTitles))
  await pane.getByRole('textbox', { name: 'Font size' }).click({ button: 'right' })
  check('a text field keeps its own menu', (await page.getByRole('menu').count()) === 0)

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

  await done(browser, logs)
}

// ── Signatures: adding one more never drops an old one
{
  const saved = Array.from({ length: 6 }, (_, i) => ({ id: `old-${i}`, kind: 'signature', png: 'data:image/png;base64,iVBORw0KGgo=', width: 10, height: 10 }))
  const { browser, page, logs } = await launch({ init: (saved) => localStorage.getItem('workspace.signatures') || localStorage.setItem('workspace.signatures', JSON.stringify(saved)), initArg: saved })
  await start(page)
  await open(page, fileURLToPath(new URL('../samples/dark-pages.pdf', import.meta.url)))
  await page.getByRole('button', { name: 'Add signature' }).click()
  await page.getByRole('dialog', { name: 'New signature' }).getByText('Type', { exact: true }).click()
  await page.getByPlaceholder('Your name').fill('Seventh')
  await page.getByRole('button', { name: 'Save signature' }).click()
  const ids = await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.signatures')).map((s) => s.id))
  check('a seventh signature keeps the other six', ids.length === 7 && saved.every((s) => ids.includes(s.id)), ids.join(' '))
  await done(browser, logs)
}
