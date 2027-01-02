import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: false })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.waitFor()
  await canvas.focus()
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const elements = () => page.evaluate(() => window.__slides.elements)
  const clipboardKey = (key) => page.keyboard.press(`ControlOrMeta+${key}`)

  await run({ cmd: 'insertShape', preset: 'rect' })
  const shape = (await elements()).at(-1)
  await run({ cmd: 'selectFrames', ids: [Number(shape.id)] })
  const initialCount = (await elements()).length

  await clipboardKey('c')
  await clipboardKey('v')
  const copied = (await elements()).at(-1)
  check('copy and paste duplicates a shape', (await elements()).length === initialCount + 1 && copied.id !== shape.id && copied.type === 'shape')
  await page.keyboard.press('Shift+ArrowRight')
  const moved = (await elements()).find(({ id }) => id === copied.id)
  check('the shape about to be cut differs from the copied shape', moved?.x > copied.x)
  await clipboardKey('x')
  const remaining = await elements()
  check('cut removes only the moved shape', remaining.length === initialCount && remaining.some(({ id }) => id === shape.id) && !remaining.some(({ id }) => id === copied.id))
  await clipboardKey('v')
  const restored = await elements()
  check('paste restores the cut shape at its moved position', restored.length === initialCount + 1 && restored.at(-1)?.x === moved?.x)

  // From the menu, where a browser's Paste gets only text.
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  const shapeMenu = async (name) => {
    const last = await page.locator('.sc-box').last().boundingBox()
    await page.mouse.click(last.x + last.width / 2, last.y + last.height / 2, { button: 'right' })
    await page.locator('.menu-item', { hasText: new RegExp(`^${name}(Ctrl|⌘|$)`) }).click()
  }
  await shapeMenu('Copy')
  await shapeMenu('Paste')
  await page.waitForFunction((n) => window.__slides.elements.length > n, restored.length, { timeout: 3000 }).catch(() => {})
  const pasted = await elements()
  check('Copy and Paste in the menu duplicate a shape', pasted.length === restored.length + 1 && pasted.at(-1).type === 'shape', JSON.stringify(pasted.map((e) => e.type)))

  await run({ cmd: 'insertTextBox' })
  const textBox = (await elements()).at(-1)
  await run({ cmd: 'beginEdit', id: Number(textBox.id), x: null, y: null })
  await run({ cmd: 'insertText', text: 'slide text' })
  await run({ cmd: 'selectAllText' })
  await clipboardKey('x')
  const boxText = async () => (await elements()).find(({ id }) => id === textBox.id)?.text
  check('cut removes text without deleting its frame', await boxText() === '')
  await clipboardKey('v')
  check('paste restores text inside the frame', await boxText() === 'slide text')

  const notes = page.getByRole('textbox', { name: 'Speaker notes' })
  await notes.fill('notes text')
  await clipboardKey('a')
  await clipboardKey('x')
  check('cut edits the focused speaker notes, not the slide', await notes.inputValue() === '' && await boxText() === 'slide text')
  await clipboardKey('v')
  check('paste goes to the focused speaker notes', await notes.inputValue() === 'notes text')

  // Text from another app, with no text open.
  const paste = (data, picture) =>
    page.evaluate(
      async ({ data, picture }) => {
        const transfer = new DataTransfer()
        for (const [type, value] of Object.entries(data)) transfer.setData(type, value)
        if (picture) {
          const c = document.createElement('canvas')
          c.width = c.height = 40
          transfer.items.add(new File([await new Promise((r) => c.toBlob(r))], 'a.png', { type: 'image/png' }))
        }
        document.querySelector('[data-engine-input]').dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
      },
      { data, picture },
    )
  const undo = () => run({ cmd: 'undo' })
  await run({ cmd: 'endEdit' })
  await run({ cmd: 'selectFrames', ids: [] })
  const start4 = (await elements()).length
  await paste({ 'text/plain': 'One\r\nTwo' })
  let all = await elements()
  check('text pasted with nothing selected gets its own text box', all.length === start4 + 1 && all.at(-1).text === 'One\nTwo', JSON.stringify(all.at(-1)))
  await undo()
  check('and is undone in one step', (await elements()).length === start4)
  await paste({ 'text/plain': 'A long line of text that goes on. '.repeat(20) })
  const long = (await elements()).at(-1)
  const slide = await page.evaluate(() => [window.__slides.width, window.__slides.height])
  check('a long text gets a box that holds it, in the middle of the slide', long.height > 200 && Math.abs(long.y + long.height / 2 - slide[1] / 2) < 2, JSON.stringify([long.y, long.height, slide]))
  await undo()
  await run({ cmd: 'selectFrames', ids: [Number(textBox.id)] })
  await paste({ 'text/plain': ' and more' })
  check('with one box selected, the text goes at its end', await boxText() === 'slide text and more' && (await elements()).length === start4, await boxText())
  await undo()
  check('which one undo takes back', await boxText() === 'slide text')
  await run({ cmd: 'selectFrames', ids: [] })
  await paste({ 'text/plain': 'alt' }, true)
  await page.waitForFunction((n) => window.__slides.elements.length > n, start4)
  all = await elements()
  check('a picture that comes with text is pasted once, as a picture', all.length === start4 + 1 && all.at(-1).type === 'image', all.slice(start4).map((e) => e.type).join())
} finally {
  await done(browser, logs)
}
