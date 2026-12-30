// A deleted table linked to a workbook: “Update all” takes its link off the list, and undoing the deletion brings
// both back, in the document and in the saved file. A link whose table is gone isn't saved.
// node tests/stress/ui/linked-excel-undo.mjs   (ENGINE=webkit for WebKit)
import { check, done, inspectorTab, launch, open, settled, start } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  const create = (kind) => page.evaluate((kind) => window.__workspace.useWorkspace.getState().newDocument(kind), kind)
  await create('xlsx')
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'Revenue' }))

  const view = page.locator('.view[data-active="true"]')
  const modal = page.getByRole('dialog', { name: 'Link from Excel' })
  const dialog = page.locator('.dialog')
  const rows = view.locator('[data-testid="linked-excel-section"] button[title="Unlink"]')

  for (const { kind, app, engine, name } of [
    { kind: 'docx', app: '__docxLinks', engine: '__docxEditor', name: 'Word' },
    { kind: 'pptx', app: '__slidesLinks', engine: '__slides', name: 'PowerPoint' },
  ]) {
    await create(kind)
    await page.waitForFunction(([app, engine]) => window[app] && window[engine], [app, engine])
    const tags = () => page.evaluate((engine) => window[engine].linkedTags().length, engine)
    /** Saves to `path`, and says whether the file has any links. */
    const save = (path) =>
      page.evaluate(
        async ([app, engine, path]) => {
          const bytes = await window[app].writeToBytes(window[engine].save())
          window.__fake.files.set(path, bytes)
          return new TextDecoder('latin1').decode(bytes).includes('writan/excel-links.json')
        },
        [app, engine, path],
      )
    const run = (cmd) => page.evaluate(([engine, cmd]) => window[engine].run(cmd), [engine, cmd])

    await inspectorTab(page, 'Insert')
    await view.locator('button[title="Link a live range or chart from an open Excel workbook"]').click()
    await modal.locator('[data-testid="excel-link-range"]').fill('A1:B2')
    await modal.locator('[data-testid="excel-link-insert-btn"]').click()
    await modal.waitFor({ state: 'detached' })
    await rows.waitFor()
    if (kind === 'docx') {
      await run({ cmd: 'selectAll' })
      await run({ cmd: 'delete', word: false })
    } else {
      // With its slide, so undo doesn't select it.
      await run({ cmd: 'addSlide', after: 0 })
      await run({ cmd: 'deleteSlides', indexes: [0] })
    }
    check(`${name}: the table is deleted`, (await tags()) === 0)

    await view.locator('[data-testid="update-all-excel-links"]').click()
    await dialog.getByRole('button', { name: 'OK', exact: true }).click()
    check(`${name}: “Update all” takes the link off the list`, (await settled(() => rows.count(), (n) => n === 0)) === 0)
    check(`${name}: and it isn’t saved`, !(await save(`/links/Gone.${kind}`)))

    await run({ cmd: 'undo' })
    check(`${name}: undo brings the table back`, (await tags()) === 1)
    check(`${name}: and its link is on the list again`, (await settled(() => rows.count(), (n) => n === 1)) === 1)
    check(`${name}: and saved`, await save(`/links/Back.${kind}`))
    await open(page, `/links/Back.${kind}`)
    check(`${name}: and there when the file opens again`, (await settled(() => rows.count(), (n) => n === 1)) === 1 && (await tags()) === 1)
  }
} finally {
  await done(browser, logs)
}
