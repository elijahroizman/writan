// What a slide shows at some places: on the page, in its thumbnail, in the picture agents get and in an exported PDF.

/** The colors at `places` (x and y, in the slide's pixels) of the open deck's first slide, by where it's drawn. */
export async function drawnColors(page, places) {
  const surface = page.locator('.sc-slide .slide-surface')
  await surface.locator('> *').first().waitFor()
  const pictures = {}
  for (const [where, on] of [['slide', surface], ['thumbnail', page.locator('.slide-thumb').first()]]) {
    pictures[where] = (await on.screenshot({ animations: 'disabled' })).toString('base64')
  }
  return page.evaluate(async ([pictures, places]) => {
    const e = window.__slides
    const out = {}
    const read = (where, canvas) => {
      const ctx = canvas.getContext('2d')
      out[where] = places.map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data.slice(0, 3)])
    }
    for (const [where, picture] of Object.entries(pictures)) {
      const image = new Image()
      image.src = `data:image/png;base64,${picture}`
      await image.decode()
      const screen = document.createElement('canvas')
      screen.width = e.width
      screen.height = e.height
      screen.getContext('2d').drawImage(image, 0, 0, e.width, e.height)
      read(where, screen)
    }
    const { draw } = await window.__loadAgentScreenTestApi()
    read("agents' picture", await draw({ width: e.width, height: e.height, items: e.paintItems(0), styles: e.styles, media: e.media }, 1))
    const { convert, PdfEngine } = await window.__loadPdfOcrTestApi()
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    const bytes = await convert.tabToPdf(tabs.find((t) => t.id === activeId))
    const reader = await PdfEngine.create()
    const pdf = document.createElement('canvas')
    try {
      const { pages: [first] } = await reader.call('open', [bytes.buffer, ''])
      // A PDF's points are bigger than the slide's pixels.
      const { width, height, bands } = await reader.call('render', [first.key, 96 / 72, null])
      pdf.width = width
      pdf.height = height
      const ctx = pdf.getContext('2d')
      for (const { y, height: rows, image, data } of bands) {
        if (image) ctx.drawImage(image, 0, y)
        else ctx.putImageData(new ImageData(new Uint8ClampedArray(data), width, rows), 0, y)
      }
    } finally {
      reader.destroy()
    }
    read('PDF', pdf)
    return out
  }, [pictures, places])
}
