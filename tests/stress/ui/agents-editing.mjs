// An AI agent doing what a person does in shared documents, through Writan's MCP server: seeing
// slides and pages as pictures, adding, moving, resizing, cropping, restacking and formatting
// pictures, shapes and text, slides, tables, Word formatting and pictures, and workbook
// formatting and structure. Each answer says what changed, and waiting says what others changed.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots and the agent's view of a slide and a page.
import { writeFileSync } from 'node:fs'
import JSZip from 'jszip'
import { BASE, launch, start, check, done, giveName, settled, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const MCP = relay.mcp
const shots = process.env.SHOTS

const a = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
await relay.share(a.page)
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))

/** An answer as the checks written before paragraph ids read it: without the ids, and without
 * the marks on the agent's own and its person's paragraphs. `raw` keeps them. */
const plain = (t) => t.replace(/\[(\d+) #[a-z][0-9a-z]{5}(?:-\d+)?\]/g, '[$1]').replace(/ \{by (?:you|[^{}]+, your person)\}/g, '')

async function mcpClient(agent, clientName) {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(`${MCP}${agent ? `?agent=${agent}` : ''}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      body: JSON.stringify(body),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return res.status === 202 ? null : res.json()
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: clientName, version: '1' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    list: () => post({ jsonrpc: '2.0', id: ++id, method: 'tools/list' }),
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      if (r.error) throw new Error(`${name}: ${JSON.stringify(r.error)}`)
      const content = r.result.content
      const raw = content.filter((c) => c.type === 'text').map((c) => c.text).join('\n')
      return { text: plain(raw), raw, images: content.filter((c) => c.type === 'image'), error: !!r.result.isError }
    },
  }
}

async function shareActive(page, name) {
  await page.getByRole('button', { name: 'Share on your network' }).click()
  await giveName(page, name)
  await page.getByLabel('Invite link', { exact: true }).waitFor()
  await page.keyboard.press('Escape')
}

/** A PNG made in the page: a block of color with a word on it, as base64. */
const png = (w, h, color, word) =>
  a.page.evaluate(
    ([w, h, color, word]) => {
      const c = document.createElement('canvas')
      c.width = w
      c.height = h
      const g = c.getContext('2d')
      g.fillStyle = color
      g.fillRect(0, 0, w, h)
      g.fillStyle = '#fff'
      g.font = `bold ${Math.round(h / 5)}px sans-serif`
      g.fillText(word, w * 0.1, h * 0.55)
      return c.toDataURL('image/png').split(',')[1]
    },
    [w, h, color, word],
  )

// An answer comes once the agent's own copy has its change. The host's gets it a moment later, so
// what the host has is read with `settled`.

/** The host's own engine's view of a shape on a slide, from 1. */
const hostShape = (slide, id) =>
  a.page.evaluate(([slide, id]) => {
    const walk = (els) => {
      for (const el of els) {
        if (el.id === id) return el
        const hit = el.children && walk(el.children)
        if (hit) return hit
      }
      return null
    }
    return walk(JSON.parse(window.__slides.doc.elements(slide - 1)))
  }, [slide, id])

const waitFor = (f, arg) => a.page.waitForFunction(f, arg, { timeout: 10_000 })
const idIn = (text) => /"(\d+)"/.exec(text)?.[1]

const codex = await mcpClient('codex', 'codex-mcp-client')

try {
  await start(a.page)

  // ── PowerPoint
  await a.page.getByRole('button', { name: /New presentation/ }).first().click()
  await a.page.waitForFunction(() => window.__slides?.slides?.length >= 1)
  await shareActive(a.page, 'Ada')
  const deck = /\.pptx {2}document: "([^"]+)"/.exec((await codex.call('list_documents')).text)?.[1]
  const added = await codex.call('add_slide', { document: deck, title: 'Today’s menu' })
  const n = Number(/Added slide (\d+)/.exec(added.text)?.[1])
  const read = await codex.call('read_document', { document: deck, slide: n })
  const title = /shape "(\d+)"[^\n]*Today’s menu/.exec(read.text)?.[1]

  // Pictures go in from data and from an address, and say where they are.
  const noodles = await codex.call('add_picture', { document: deck, slide: n, data: await png(800, 400, '#c0392b', 'Noodles'), name: 'Noodles', x: 40, y: 200, width: 400 })
  const p1 = idIn(noodles.text)
  await waitFor(([n, id]) => JSON.parse(window.__slides.doc.elements(n - 1)).some((el) => el.id === id && el.type === 'image'), [n, p1])
  check('the host gets the picture', true)
  // Only https addresses are taken: the test's own server stands in for one.
  await a.page.route('https://pictures.test/favicon.svg', async (route) => route.fulfill({ response: await route.fetch({ url: `${BASE}favicon.svg` }), headers: { 'access-control-allow-origin': '*' } }))
  const logo = await codex.call('add_picture', { document: deck, slide: n, url: 'https://pictures.test/favicon.svg', height: 120 })
  const p2 = idIn(logo.text)

  // Moving and resizing keeps proportions unless told not to, and says what it overlaps.
  await codex.call('edit_shape', { document: deck, slide: n, shape: p1, x: 100, y: 180, width: 600 })
  const isMoved = (s) => Math.round(s?.x) === 100 && Math.round(s?.width) === 600
  const host = await settled(() => hostShape(n, p1), isMoved)
  check('the host sees it moved', isMoved(host), JSON.stringify(host))
  const alt = await codex.call('edit_shape', { document: deck, slide: n, shape: p1, alt_text: 'Noodles in a bowl' })
  const hostAlt = await settled(async () => (await hostShape(n, p1))?.alt, (alt) => !!alt?.text)
  check('edit_shape sets alt text, and the host has it', !alt.error && /alt text “Noodles in a bowl”/.test(alt.text) && hostAlt?.text === 'Noodles in a bowl', alt.text)

  // Cropping: fill a square frame, then fit the whole picture again, then cut a side.
  await codex.call('edit_shape', { document: deck, slide: n, shape: p1, width: 300, height: 300, keep_proportions: false })
  await codex.call('crop_picture', { document: deck, slide: n, shape: p1, fit: 'fill' })
  await codex.call('crop_picture', { document: deck, slide: n, shape: p1, left: 0.5 })
  const hostCrop = await settled(async () => (await hostShape(n, p1))?.crop, (crop) => crop?.[0] === 0.5)
  check('the host sees the crop', hostCrop?.[0] === 0.5, JSON.stringify(hostCrop))

  // Text formatting: the whole shape, a paragraph, or a word.
  await codex.call('format_text', { document: deck, slide: n, shape: title, size: 54, bold: true, color: '#1F4E79', align: 'center', font: 'Georgia' })
  const box = await codex.call('add_shape', { document: deck, slide: n, kind: 'text box', text: 'Pad thai\nGreen curry', x: 760, y: 200, width: 400, height: 120, size: 24 })
  const tb = idIn(box.text)
  const isFormatted = (style) => style?.fontSize === 54 && !!style.bold && style.fontFamily === 'Georgia'
  const hostStyle = await settled(async () => (await hostShape(n, title))?.textStyle, isFormatted)
  check('the host gets the formatting', isFormatted(hostStyle), JSON.stringify(hostStyle))
  await codex.call('edit_shape', { document: deck, slide: n, shape: tb, like: title })
  const likeStyle = await settled(async () => (await hostShape(n, tb))?.textStyle, isFormatted)
  check('edit_shape copies another shape’s look with `like`', isFormatted(likeStyle), JSON.stringify(likeStyle))
  await codex.call('undo', { document: deck })
  const hostLines = await settled(async () => (await hostShape(n, tb))?.text, (text) => text === 'Pad thai\nGreen curry')
  check('the host gets both lines', hostLines === 'Pad thai\nGreen curry', hostLines)

  // Shapes: fill and outline, copies, groups, deleting.
  const rect = await codex.call('add_shape', { document: deck, slide: n, kind: 'rounded rectangle', x: 60, y: 520, width: 300, height: 120, fill: '#FFE699', outline: 'none', text: 'Specials' })
  const r1 = idIn(rect.text)
  const spaced = await codex.call('format_text', { document: deck, slide: n, shape: tb, highlight: 'accent4', line_spacing: 1.5, space_after: 6, columns: 2 })
  const inColumns = await settled(() => a.page.evaluate(([n, id]) => {
    const e = window.__slides
    e.run({ cmd: 'setActive', index: n - 1 })
    e.run({ cmd: 'selectFrames', ids: [Number(id)] })
    return JSON.parse(e.doc.selectedText())
  }, [n, tb]), (t) => t?.columns === 2)
  check('format_text highlights, spaces and puts in columns', !spaced.error && inColumns?.highlight?.endsWith('@accent4') && inColumns.lineSpacing === 1.5 && inColumns.spaceAfter === 6, `${spaced.text} ${JSON.stringify(inColumns)}`)
  await codex.call('undo', { document: deck })
  const clip = await a.page.evaluate((n) => {
    const e = window.__slides
    e.run({ cmd: 'setActive', index: n - 1 })
    const [media, poster] = ['video/mp4', 'image/png'].map((type) => e.doc.addPicture(new Uint8Array(60), type))
    return e.run({ cmd: 'insertClip', clip: { video: true, media, poster, width: 160, height: 90, length: 1000, name: 'Clip' } })
  }, n)
  const played = await settled(() => codex.call('edit_shape', { document: deck, slide: n, shape: clip, play: { starts: 'by itself', loop: true } }), (r) => !r.error)
  check('edit_shape sets how a video plays', !played.error && /plays a video by itself, in a loop/.test(played.text), played.text)
  await codex.call('delete_shapes', { document: deck, slide: n, shapes: [clip] })
  const reshaped = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, kind: 'chevron', adjust: { adj: 30000 } })
  const chevron = await settled(() => hostShape(n, r1), (s) => s?.preset === 'chevron')
  check('edit_shape makes it another shape, and adjusts it', !reshaped.error && /chevron \(adj 30000\)/.test(reshaped.text) && chevron.adjust?.[0]?.[1] === 30000, reshaped.text)
  const jumping = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, link: 'slide 1' })
  check('edit_shape links to a slide', !jumping.error && /a click goes to a slide/.test(jumping.text), jumping.text)
  const misfit = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, kind: 'hexagon', adjust: { adj7: 1 } })
  check('a wrong adjustment changes nothing, and says which there are', misfit.error && /adj \(25000\), vf \(115470\)/.test(misfit.text) && (await hostShape(n, r1)).preset === 'chevron', misfit.text)
  const lookedOver = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, fill: { gradient: ['#1F4E79', '#FFFFFF80'], angle: 45 }, outline: '#C00000', outline_width: 3, outline_dash: 'dash', effects: { shadow: 'bottom right', soft_edges: 2 } })
  const isDressed = (s) => s?.shapeStyle?.fillKind === 'gradient' && s.shapeStyle.strokeWidth === 3 && s.shapeStyle.effects?.join() === 'shadow,soft edges'
  const hostLook = await settled(() => hostShape(n, r1), isDressed)
  check('edit_shape sets a gradient, an outline and effects', !lookedOver.error && /gradient fill; outline #c00000 3pt; with shadow, soft edges/.test(lookedOver.text) && isDressed(hostLook), lookedOver.text)
  const themed = await codex.call('add_shape', { document: deck, slide: n, kind: 'text box', text: 'Specials', x: 60, y: 660, width: 300, height: 40, color: 'accent1-25' })
  check('a color can be the theme’s', !themed.error && /@accent1-25/.test(themed.text), themed.text)
  await codex.call('undo', { document: deck })
  const tiled = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, fill: { picture: { data: await png(40, 40, '#2980b9', '') }, tile: true }, effects: { shadow: 'none' } })
  check('and a picture', !tiled.error && /picture fill; outline #c00000 3pt; with soft edges/.test(tiled.text), tiled.text)
  const noPattern = await codex.call('edit_shape', { document: deck, slide: n, shape: r1, fill: { pattern: 'tartan' } })
  check('a pattern there isn’t says which there are', noPattern.error && /pct5/.test(noPattern.text), noPattern.text)
  const grouped = await codex.call('group_shapes', { document: deck, slide: n, shapes: [r1, tb] })
  const g = /Grouped as shape "(\d+)"/.exec(grouped.text)?.[1]
  const ungrouped = await codex.call('ungroup_shapes', { document: deck, slide: n, group: g })
  check('ungroup_shapes takes it apart', !ungrouped.error && /Ungrouped into/.test(ungrouped.text), ungrouped.text)
  await waitFor(([n, id]) => JSON.parse(window.__slides.doc.elements(n - 1)).some((el) => el.id === id), [n, tb])
  const shapesBefore = (await a.page.evaluate((n) => JSON.parse(window.__slides.doc.elements(n - 1)).length, n))
  const badColor = await codex.call('add_shape', { document: deck, slide: n, kind: 'oval', outline: 'not a color' })
  check('a bad color is refused before anything is added', badColor.error && (await a.page.evaluate((n) => JSON.parse(window.__slides.doc.elements(n - 1)).length, n)) === shapesBefore, badColor.text)
  const line = await codex.call('add_shape', { document: deck, slide: n, kind: 'line', x: 60, y: 660, width: 300 })
  const l1 = idIn(line.text)
  await codex.call('delete_shapes', { document: deck, slide: n, shapes: [l1] })
  const del = await codex.call('delete_shapes', { document: deck, slide: n, shapes: [p2] })
  check('delete_shapes deletes', !del.error && !(await settled(() => hostShape(n, p2), (s) => !s)), del.text)

  // Tables grow to fit what's written.
  const table = await codex.call('add_shape', { document: deck, slide: n, kind: 'table', rows: 2, columns: 2, x: 700, y: 480, width: 500, height: 160 })
  const t1 = idIn(table.text)
  const cells = await codex.call('set_table_text', { document: deck, slide: n, shape: t1, cells: [['Dish', 'Price', 'Spicy'], ['Pad thai', '$12', 'No'], ['Green curry', '$14', 'Yes']], fill: '#12AB34' })
  const shaded = await settled(() => a.page.evaluate((n) => window.__slides.html(n - 1).includes('#12ab34'), n), (is) => is)
  check('and colors them', shaded)
  check('set_table_text fills cells and grows the table', !cells.error && /3 rows × 3 columns/.test(cells.text) && cells.text.includes('Green curry'), cells.text)

  // The agent sees the slide, with each shape's id on it.
  const view = await codex.call('view_document', { document: deck, slide: n })
  check('view_document gives a picture of the slide', view.images.length === 1 && view.images[0].mimeType === 'image/jpeg' && view.images[0].data.length > 1000 && /1280 × 720/.test(view.text), view.text.slice(0, 200))
  if (shots) writeFileSync(`${shots}/agent-view-slide.jpg`, Buffer.from(view.images[0].data, 'base64'))

  // Slides: copy, move, hide, layout, delete.
  const before = await a.page.evaluate(() => window.__slides.slides.length)
  await codex.call('add_slide', { document: deck, copy: n })
  await waitFor((k) => window.__slides.slides.length === k, before + 1)
  await codex.call('edit_slide', { document: deck, slide: n + 1, to: 1 })
  await codex.call('edit_slide', { document: deck, slide: 1, hidden: true })
  await waitFor(() => window.__slides.slides[0].hidden === true)
  const gone = await codex.call('delete_slide', { document: deck, slide: 1 })
  check('delete_slide deletes it', !gone.error, gone.text)
  await waitFor((k) => window.__slides.slides.length === k, before)

  // One from another open presentation, which the page's own engine isn't mixed up with.
  const other = await a.page.evaluate(() => {
    window.__deck = window.__slides
    const w = window.__workspace.useWorkspace
    const was = w.getState().activeId
    w.getState().newDocument('pptx')
    return { id: w.getState().activeId, was }
  })
  await a.page.waitForFunction(() => window.__slides !== window.__deck && window.__slides?.slides.length === 2)
  await a.page.evaluate((was) => {
    window.__slides.run({ cmd: 'notes', index: 1, text: 'From elsewhere' })
    window.__slides = window.__deck
    window.__workspace.useWorkspace.getState().activate(was)
  }, other.was)
  const brought = await codex.call('add_slide', { document: deck, copy: 2, from: other.id, after: 0 })
  // Letting the agent in there opened it again.
  await a.page.evaluate(() => (window.__slides = window.__deck) && null)
  await waitFor((k) => window.__slides.slides.length === k, before + 1)
  check('add_slide copies a slide of another presentation', !brought.error && (await a.page.evaluate(() => window.__slides.slides[0].notes)) === 'From elsewhere', brought.text)
  const mixed = await codex.call('add_slide', { document: deck, copy: 2, from: other.id, title: 'No' })
  check('and says what can’t go with that', mixed.error && mixed.text.includes('title'), mixed.text)
  await codex.call('delete_slide', { document: deck, slide: 1 })
  await waitFor((k) => window.__slides.slides.length === k, before)

  const tinted = await codex.call('edit_slide', { document: deck, slide: n, background: '#E8EEF4' })
  check('edit_slide sets a background', !tinted.error && /background #?E8EEF4/i.test(tinted.text), tinted.text)
  const untinted = await codex.call('edit_slide', { document: deck, slide: n, background: 'none' })
  check('and takes it off', !untinted.error && !untinted.text.includes('background'), untinted.text)

  // Layouts, masters and themes: the shape tools take a layout by name.
  {
    const design = await codex.call('read_document', { document: deck })
    const plainLayout = /Layouts: ([^,.]+)/.exec(design.text)[1]
    check('read_document lists the masters and their themes', /Masters: “.+” \(.+ headings, .+ text, .*accent1 #/.test(design.text), design.text.slice(0, 400))
    const made = await codex.call('edit_layout', { document: deck, layout: plainLayout, add: 'copy', name: 'Agent layout', background: '#E8EEF4', placeholder: 'pic' })
    check('edit_layout copies one and changes it', !made.error && made.text.includes('Layout “Agent layout”'), made.text)
    const onIt = await codex.call('add_shape', { document: deck, slide: 'Agent layout', kind: 'rectangle', x: 10, y: 10, width: 50, height: 50 })
    check('add_shape puts one on a layout', !onIt.error && onIt.text.includes('on layout “Agent layout”'), onIt.text)
    const seen = await codex.call('view_document', { document: deck, slide: 'Agent layout' })
    check('view_document shows a layout', !seen.error && seen.images.length === 1 && seen.text.startsWith('Layout “Agent layout”'), seen.text.slice(0, 200))
    const themed = await codex.call('edit_theme', { document: deck, colors: { accent1: '#C0392B' }, heading_font: 'Georgia' })
    check('edit_theme changes colors and fonts', !themed.error && themed.text.includes('accent1 #C0392B') && themed.text.includes('Georgia headings'), themed.text.slice(0, 400))
    const newMaster = await codex.call('edit_layout', { document: deck, layout: 'Agent layout', add: 'master', name: 'Agent master' })
    check('edit_layout adds a master', !newMaster.error && newMaster.text.includes('Master “Agent master”'), newMaster.text.slice(0, 300))
    const removed = await codex.call('edit_layout', { document: deck, layout: 'Agent master', delete: true })
    check('and deletes it', !removed.error && !(await codex.call('read_document', { document: deck })).text.includes('Agent master'), removed.text)
    const wrong = await codex.call('add_shape', { document: deck, slide: 'No such layout', kind: 'oval' })
    check('a layout that isn’t there is refused with those that are', wrong.error && wrong.text.includes('Agent layout'), wrong.text.slice(0, 200))
  }

  // The slide number, date and footer, and the slide size.
  const said = await codex.call('comment_slide', { document: deck, slide: n, shape: title, words: 'menu', text: 'Which day?' })
  const answered = await codex.call('comment_slide', { document: deck, slide: n, action: 'reply', comment: 1, text: 'Friday' })
  const missing = await codex.call('comment_slide', { document: deck, slide: n, shape: title, words: 'dinner', text: 'No' })
  const closed = await codex.call('comment_slide', { document: deck, slide: n, action: 'resolve', comment: 1 })
  const seen = await settled(() => a.page.evaluate((i) => window.__slides.slides[i].comments ?? [], n - 1), (c) => c[0]?.resolved)
  const liked = await codex.call('comment_slide', { document: deck, slide: n, action: 'react', comment: 1, emoji: '👍' })
  const given = await codex.call('comment_slide', { document: deck, slide: n, action: 'assign', comment: 1, assign_to: 'Ada', due: '2027-01-31' })
  check('comments have no reaction or task commands', liked.error && given.error, `${liked.text}\n${given.text}`)
  check('comment_slide comments on words, answers and resolves, and everyone sees it', !said.error && !answered.error && missing.error && /comment 1 on shape "\d+" “menu” \(resolved\) Codex: Which day\? → Codex: Friday/.test(closed.text) && seen[0].quote === 'menu' && seen[0].replies.length === 1, `${said.text}\n${missing.text}\n${closed.text}\n${JSON.stringify(seen)}`)
  const flown = await codex.call('animate_slide', { document: deck, slide: n, shape: title, effect: 'Fly in', option: 'from left', duration: 1.5 })
  const slower = await codex.call('animate_slide', { document: deck, slide: n, action: 'change', animation: 1, option: 'from top', delay: 0.5, repeat: 2 })
  const round = await codex.call('animate_slide', { document: deck, slide: n, shape: title, type: 'motion path', effect: 'Circle', start: 'after previous', to: 1 })
  const noSuch = await codex.call('animate_slide', { document: deck, slide: n, shape: title, effect: 'Explode' })
  const moving = await settled(() => a.page.evaluate((i) => window.__slides.animations(i), n - 1), (l) => l[0]?.effects.length === 2)
  check('animate_slide adds, changes and orders animations, and everyone sees them', !flown.error && /entrance Fly in from left on shape/.test(flown.text) && /Fly in from top .*takes 1.5 s, after 0.5 s, 2 times/.test(slower.text) && !round.error && noSuch.error && /Wipe/.test(noSuch.text) && moving[0].effects.map((x) => `${x.class} ${x.preset} ${x.start}`).join() === 'path 1 after,entr 2 click', `${flown.text}\n${slower.text}\n${round.text}\n${noSuch.text}\n${JSON.stringify(moving).slice(0, 400)}`)
  const lessAnimated = await codex.call('animate_slide', { document: deck, slide: n, action: 'delete', animation: 1 })
  check('and deletes them', !lessAnimated.error && !/Circle/.test(lessAnimated.text) && /animation 1: entrance Fly in/.test((await codex.call('read_document', { document: deck, slide: n })).text), lessAnimated.text)
  const sales = await codex.call('set_slide_chart', { document: deck, slide: n, kind: 'line', title: 'Dishes', legend: 'right', data: [['', 'Lunch', 'Dinner'], ['Mon', 12, 30], ['Tue', 15, null]], x: 700, y: 60, width: 400, height: 300 })
  const salesId = /Added chart "(\d+)"/.exec(sales.text)?.[1]
  const built = await codex.call('animate_slide', { document: deck, slide: n, shape: salesId, effect: 'Wipe', build: 'series' })
  const readOnly = await Promise.all([{ afterwards: 'dim' }, { text: 'letters' }].map((more) => codex.call('animate_slide', { document: deck, slide: n, action: 'change', animation: 2, ...more })))
  const [readOnlySound, unknown] = [await codex.call('animate_slide', { document: deck, slide: n, action: 'change', animation: 2, sound_data: 'AAAA' }), await codex.call('animate_slide', { document: deck, slide: n, action: 'change', animation: 1, build: 'series' })]
  check('animate_slide builds a chart by series', !built.error && /Wipe .*by series, on click 2, takes /.test(built.text), built.text)
  check('and leaves what follows an animation alone', readOnly.every((r) => r.error && /read-only/.test(r.text)), readOnly.map((r) => r.text).join('\n'))
  check('and says what can’t be', /read-only/.test(readOnlySound.text) && readOnlySound.error && unknown.error, `${readOnlySound.text}\n${unknown.text}`)
  const unbuilt = await codex.call('animate_slide', { document: deck, slide: n, action: 'delete', animation: 2 })
  check('and it’s one animation to delete', !unbuilt.error && !/animation 2/.test(unbuilt.text), unbuilt.text)
  const grown = await codex.call('set_slide_chart', { document: deck, slide: n, shape: salesId, kind: 'column', grouping: 'stacked', data: [['', 'Lunch'], ['Mon', 12], ['Tue', 15], ['Wed', 9]], colors: ['#1F4E79'] })
  const badData = await codex.call('set_slide_chart', { document: deck, slide: n, data: [['', 'Lunch'], ['Mon', 'many']] })
  const chartsOnSlide = () => a.page.evaluate((i) => JSON.parse(window.__slides.doc.elements(i)).filter((el) => el.type === 'chart').length, n - 1)
  const noAxes = await codex.call('set_slide_chart', { document: deck, slide: n, kind: 'pie', x_title: 'Day' })
  const manyColors = await codex.call('set_slide_chart', { document: deck, slide: n, shape: salesId, kind: 'pie', colors: ['#111111', '#222222'] })
  check('set_slide_chart changes nothing when it can’t do all of it', noAxes.error && manyColors.error && (await chartsOnSlide()) === 1, `${noAxes.text}\n${manyColors.text}`)
  const chartNow = await settled(() => a.page.evaluate(([i, id]) => window.__slides.chartInfo(i, Number(id)), [n - 1, salesId]), (c) => c?.kind === 'column')
  const chartRead = (await codex.call('read_document', { document: deck, slide: n })).text
  check('set_slide_chart adds a chart and changes its data and kind', !sales.error && /Mon \| 12 \| 30/.test(sales.text) && !grown.error && badData.error && /isn’t a number/.test(badData.text) && chartNow.series.length === 1 && chartNow.series[0].color.toUpperCase() === '#1F4E79' && chartNow.title === 'Dishes' && /stacked column chart; titled “Dishes”/.test(chartRead) && /Wed \| 9/.test(chartRead), `${sales.text}\n${grown.text}\n${badData.text}\n${JSON.stringify(chartNow)}`)
  await codex.call('delete_shapes', { document: deck, slide: n, shapes: [salesId] })
  const feet = await codex.call('set_footers', { document: deck, slide: n, number: true, footer: 'Agent footer' })
  check('set_footers shows them on a slide', !feet.error && feet.text.includes('Agent footer') && feet.text.includes('sldNum placeholder'), feet.text)
  const section = await codex.call('edit_section', { document: deck, before: 2, name: 'Results' })
  check('edit_section adds a section', !section.error && /2\. “Results”: slide/.test(section.text), section.text)
  await waitFor(() => window.__slides.sections.length === 2)
  const sized = await codex.call('set_slide_size', { document: deck, width: 10, height: 7.5 })
  await waitFor(() => window.__slides.width === 960)
  check('set_slide_size resizes everyone’s slides', !sized.error && sized.text.includes('960 × 720'), sized.text)
  await codex.call('undo', { document: deck })
  await waitFor(() => window.__slides.width === 1280)

  // Waiting says which slide and shape someone else changed.
  const waiting = codex.call('wait_for_changes', { document: deck, seconds: 15 })
  await new Promise((r) => setTimeout(r, 1000))
  await a.page.evaluate(([n, id]) => {
    const e = window.__slides
    e.run({ cmd: 'setActive', index: n - 1 })
    const el = JSON.parse(e.doc.elements(n - 1)).find((x) => x.id === id)
    e.run({ cmd: 'setBox', id: Number(id), x: 20, y: el.y, w: el.width, h: el.height, rot: 0 })
  }, [n, p1])
  const heard = await waiting
  check('wait_for_changes says who changed which slide and shape', heard.text.includes('Ada changed it') && heard.text.includes(`Slide ${n}:`) && heard.text.includes(`changed shape "${p1}"`) && /at x 20,/.test(heard.text), heard.text)
  if (shots) await a.page.screenshot({ path: `${shots}/agent-slides-host.png` })

  // ── Word
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Menu')
  await a.page.keyboard.press('Enter')
  await a.page.keyboard.type('Every dish is made to order.')
  await shareActive(a.page, 'Ada')
  const docs = await codex.call('list_documents')
  const docId = /\.docx {2}document: "([^"]+)"/.exec(docs.text)?.[1]
  const boldWord = await codex.call('format_text', { document: docId, from: 2, find: 'dish', bold: true })
  const unbold = await codex.call('format_text', { document: docId, from: 1, to: 2, bold: false })
  const dish = await codex.call('format_text', { document: docId, from: 2, find: 'dish', italic: false })
  check('bold false unbolds paragraphs that are partly bold', !boldWord.error && /bold/.test(boldWord.text.split('\n')[0]) && !unbold.error && !dish.error && !/bold/.test(dish.text.split('\n')[0]), `${boldWord.text}\n${dish.text}`)
  const heading = await codex.call('format_text', { document: docId, from: 1, italic: false })
  const alike = await codex.call('format_text', { document: docId, from: 2, like: 1, style: 'Heading 2' })
  await codex.call('undo', { document: docId })
  check('format_text copies a paragraph’s formatting with `like`, under a style given with it', !alike.error && /Heading ?2/.test(alike.text.split('\n')[0]), alike.text)
  check('…and every paragraph in the range', !heading.error && !/bold/.test(heading.text.split('\n')[0]), heading.text)
  const themeInk = await codex.call('format_text', { document: docId, from: 2, find: 'dish', color: 'accent1+40' })
  const themeShading = await codex.call('format_paragraphs', { document: docId, from: 2, shading: 'accent4+80' })
  await codex.call('undo', { document: docId })
  await codex.call('undo', { document: docId })
  check('in a Word document a color can be the theme’s', !themeInk.error && /color [0-9A-F]{6}@accent1\+40/.test(themeInk.text) && !themeShading.error && /@accent4\+80/.test(themeShading.text), `${themeInk.text}\n${themeShading.text}`)
  const callout = await codex.call('edit_style', { document: docId, name: 'Callout', like: 2, color: '#C00000', small_caps: true, letter_spacing: 1.5, space_before: 12 })
  check('edit_style makes a style like a paragraph, which goes in it', !callout.error && /Made the style “Callout”.*small caps.*color C00000.*1\.5pt apart.*12pt before/.test(callout.text), callout.text)
  const styled = (await codex.call('read_document', { document: docId })).text
  check('…and shows as its style', /\[2\] \(Callout\)/.test(styled), styled)
  await a.page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.styleOptions()).some((o) => o.name === 'Callout'))
  const bigger = await codex.call('edit_style', { document: docId, name: 'Heading 2', size: 30, bold: true })
  check('it changes one of Word’s own', !bigger.error && /Changed the style “Heading 2”: .*30pt, bold/.test(bigger.text), bigger.text)
  const loop = await codex.call('edit_style', { document: docId, name: 'Normal', based_on: 'Callout' })
  check('a style can’t be based on itself by way of another', loop.error && /isn’t based on it/.test(loop.text), loop.text)
  const term = await codex.call('edit_style', { document: docId, name: 'Term', for_text: true, italic: true })
  const termed = await codex.call('format_text', { document: docId, from: 2, find: 'dish', style: 'Term' })
  check('a style for words goes on the words', !term.error && !termed.error && /italic/.test(termed.text), `${term.text}\n${termed.text}`)
  const refusedStyle = await codex.call('edit_style', { document: docId, name: 'Callout', like: 1, new_name: 'Term' })
  check('a refused change does nothing', refusedStyle.error && !/Callout/.test(/\[1\].*/.exec((await codex.call('read_document', { document: docId })).text)[0]), refusedStyle.text)
  const kept = await codex.call('edit_style', { document: docId, name: 'Normal', delete: true })
  check('Word’s own can’t be deleted', kept.error, kept.text)
  for (const name of ['Term', 'Callout']) await codex.call('edit_style', { document: docId, name, delete: true })
  check('deleting one leaves its paragraph Normal', /\[2\] Every dish/.test((await codex.call('read_document', { document: docId })).text))
  const boxed = await codex.call('format_paragraphs', { document: docId, from: 2, borders: ['top', 'bottom'], border_line: 'double', border_color: '#2F5496', shading: '#FFF2CC', tab_stops: [{ inches: 6.5, align: 'right', leader: 'dot' }], keep_with_next: true })
  check('format_paragraphs sets borders, shading, tab stops and keeping together', !boxed.error && /top border double 0\.5pt 2F5496, 1pt from the text; bottom border double.*shaded FFF2CC; tab stops at 6\.5in right with dot leader; kept with the next/.test(boxed.text), boxed.text)
  await codex.call('format_paragraphs', { document: docId, from: 2, border_width: 1.5 })
  const both = await codex.call('format_paragraphs', { document: docId, from: 1, to: 2 })
  const thick = await codex.call('format_paragraphs', { document: docId, from: 2 })
  check('…changes one of them alone, and says what’s there', /top border double 1\.5pt 2F5496/.test(thick.text) && /shaded FFF2CC/.test(thick.text) && /differs/.test(both.text), `${thick.text}\n${both.text}`)
  const waved = await codex.call('format_paragraphs', { document: docId, from: 2, border_line: 'doubleWave', border_distance: 6 })
  check('…in any of Word’s lines, as far from the text as asked', /top border doubleWave 1\.5pt 2F5496, 6pt from the text/.test(waved.text), waved.text)
  const oneSide = await codex.call('format_paragraphs', { document: docId, from: 1, to: 2, border_side: 'left', border_line: 'single' })
  const still = await codex.call('format_paragraphs', { document: docId, from: 2 })
  check('…and one side alone, where the paragraphs’ others differ', !oneSide.error && /top border doubleWave/.test(still.text) && /left border single/.test(still.text), still.text)
  await codex.call('undo', { document: docId })
  const lineOnly = await codex.call('format_paragraphs', { document: docId, from: 1, border_line: 'dotted' })
  check('…and needs the sides for a paragraph without borders', lineOnly.error && /Give borders/.test(lineOnly.text), lineOnly.text)
  const plainAgain = await codex.call('format_paragraphs', { document: docId, from: 2, borders: [], shading: 'none', tab_stops: [], keep_with_next: false })
  check('…and takes it all off', /no borders, shading or tab stops/.test(plainAgain.text), plainAgain.text)
  const outline = await codex.call('edit_list', { document: docId, from: 1, to: 2, levels: [{ number: 'upperRoman', text: 'Part %1' }, { number: 'decimal', text: '%1.%2' }] })
  const second = await codex.call('edit_list', { document: docId, from: 2, level: 2 })
  check('edit_list makes a list with levels of its own, and moves a paragraph to one', !outline.error && /number 1 at level 1 of a list whose levels start “Part I”, “I\.1”/.test(outline.text) && /at level 2/.test(second.text), `${outline.text}\n${second.text}`)
  const relabeled = await codex.call('edit_list', { document: docId, from: 1, levels: [{}, { number: 'lowerLetter', text: '(%2)' }] })
  check('…and changes one level alone', /“Part I”, “\(a\)”, “i\.”/.test(relabeled.text), relabeled.text)
  const again = await codex.call('edit_list', { document: docId, from: 1, number: 7, style_name: 'Parts', levels: [{ bold: true, color: '#C00000' }] })
  check('…starts it again at a number, and names its levels', /number 7 at level 1 of a list in the list style “Parts”/.test(again.text), again.text)
  for (let i = 0; i < 4; i++) await codex.call('undo', { document: docId })
  const unlisted = await codex.call('edit_list', { document: docId, from: 1 })
  check('…and undoing takes the paragraphs out', unlisted.error && /isn’t in a list/.test(unlisted.text), unlisted.text)
  await codex.call('format_text', { document: docId, from: 1, bold: true })
  await codex.call('insert_paragraphs', { document: docId, after: 2, text: 'Pad thai\nGreen curry' })
  await codex.call('format_text', { document: docId, from: 3, to: 4, list: 'bullet' })
  const tbl = await codex.call('insert_table', { document: docId, after: 4, cells: [['Dish', 'Price'], ['Pad thai', '$12']] })
  const cellPara = Number(/\[(\d+)\] \(in a table, row 2, column 1\)/.exec(tbl.text)?.[1])
  const dressed = await codex.call('edit_table', { document: docId, paragraph: cellPara, style: 'Grid Table 4 Accent 1', first_column: false })
  check('edit_table puts a table in one of Word’s styles', !dressed.error && /in the style “Grid Table 4 Accent 1”, with a look for its header row, banded rows\./.test(dressed.text), dressed.text)
  const wrong = await codex.call('edit_table', { document: docId, paragraph: cellPara, style: 'Fancy' })
  check('…and an unknown style is refused with the ones there are', wrong.error && /The document has: .*Grid Table 4 Accent 1/.test(wrong.text), wrong.text)
  await codex.call('undo', { document: docId })
  const brk = await codex.call('insert_page_break', { document: docId, before: 2 })
  check('insert_page_break starts a paragraph on a new page', !brk.error && /starts page 2, and is paragraph 3 now/.test(brk.text) && /\[2\] \[page break\]\n\[3[^\]]*\] \S/.test(brk.text), brk.text)
  await codex.call('set_header_footer', { document: docId, which: 'footer', text: 'Menu\nPage {page} of {pages}', align: 'center' })
  await codex.call('set_header_footer', { document: docId, which: 'header', text: 'Draft' })
  await codex.call('set_header_footer', { document: docId, which: 'header', text: 'Final' })
  const framed = (await codex.call('read_document', { document: docId })).text
  check('read_document gives both', framed.includes('Header: “Final”') && framed.includes('Footer: “Menu\nPage {page} of {pages}”') && framed.includes('[page break]'), framed)
  await a.page.waitForFunction(() => /Page 1 of 2/.test(document.querySelector('.docx-pages')?.textContent ?? ''))
  check('the person sees the page number', true)
  for (const undone of ['Final', 'Draft', 'footer', 'break']) await codex.call('undo', { document: docId }).then((r) => check(`undo takes back the ${undone}`, !r.error && /Undone/.test(r.text), r.text))
  // Page layout: a section on its side, columns, headers of their own, and a watermark.
  {
    const layout = (args) => codex.call('edit_page_layout', { document: docId, ...args })
    const asIs = await layout({})
    check('edit_page_layout says how pages are', !asIs.error && /The document is portrait, .* in one column\./.test(asIs.text), asIs.text)
    const turned = await layout({ from: 2, to: 2, orientation: 'landscape', margins: { left: 0.5 } })
    check('…turns some paragraphs’ pages', !turned.error && /Section 2 of 3, which starts on a new page, is landscape, .*0\.5 \(left\)/.test(turned.text), turned.text)
    const cols = await layout({ from: 2, columns: 2, column_line: true })
    check('…puts their section in columns', !cols.error && /in 2 columns .* apart with a line between them/.test(cols.text), cols.text)
    const starts = await layout({ from: 2, section_break: 'odd_page' })
    check('…changes where a section starts', !starts.error && /Section 2 of 3, which starts on an odd page/.test(starts.text), starts.text)
    const joined = await layout({ from: 2, remove_section_break: true })
    check('…and joins it to the one before', !joined.error && /Section 1 of 2/.test(joined.text), joined.text)
    const none = await layout({ from: 1, remove_section_break: true })
    check('…which the first can’t be', none.error && /first section/.test(none.text), none.text)
    const refused = await layout({ from: 1, to: 3, column_break: true })
    check('…and a break at a range of paragraphs is refused, not put in place of them', refused.error && /without to/.test(refused.text), refused.text)
    for (let i = 0; i < 4; i++) await codex.call('undo', { document: docId })
    const whole = await layout({})
    check('undo takes each back', whole.text === asIs.text, whole.text)
    // A section that starts with a table: a break at the paragraph after it is another one's start.
    const wide = await layout({ from: cellPara - 2, to: cellPara + 2, orientation: 'landscape' })
    const under = await layout({ from: cellPara + 2, section_break: 'new_page' })
    check('…and a break after a table that starts a section makes another', /Section 2 of 2/.test(wide.text) && /Section 3 of 3/.test(under.text), `${wide.text}\n${under.text}`)
    for (let i = 0; i < 2; i++) await codex.call('undo', { document: docId })
    await codex.call('set_header_footer', { document: docId, which: 'header', text: 'Every page' })
    await layout({ first_page_header: true })
    const cover = await codex.call('set_header_footer', { document: docId, which: 'header', text: 'Cover', page: 1 })
    check('set_header_footer gives the first page its own', !cover.error, cover.text)
    for (let i = 0; i < 3; i++) await codex.call('undo', { document: docId })
    const marked = await codex.call('set_watermark', { document: docId, text: 'DRAFT', color: '#C00000' })
    const isMarked = await codex.call('set_watermark', { document: docId })
    check('set_watermark puts words behind the text', !marked.error && /says “DRAFT”/.test(isMarked.text), `${marked.text}\n${isMarked.text}`)
    const twoDots = 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEUlEQVR42mNk+M9QzwADjAwAEQAB/xZJ6fQAAAAASUVORK5CYII='
    const drawn = await codex.call('set_watermark', { document: docId, data: twoDots })
    check('…or a picture', !drawn.error && /is a picture/.test((await codex.call('set_watermark', { document: docId })).text), drawn.text)
    const cleared = await codex.call('set_watermark', { document: docId, text: '' })
    check('…and takes it out', !cleared.error && /There’s no watermark\./.test((await codex.call('set_watermark', { document: docId })).text), cleared.text)
    for (let i = 0; i < 3; i++) await codex.call('undo', { document: docId })
  }
  // Captions, and what refers to them.
  {
    const refs = (name, args) => codex.call(name, { document: docId, ...args })
    const asIs = (await codex.call('read_document', { document: docId })).text
    const captioned = await refs('edit_caption', { paragraph: cellPara, text: ': What dishes cost' })
    const n = Number(/The caption is paragraph (\d+)/.exec(captioned.text)?.[1])
    check('edit_caption numbers a table’s caption, above it', !captioned.error && /\(Caption\) Table 1: What dishes cost/.test(captioned.text), captioned.text)
    const pointed = await refs('edit_cross_reference', { paragraph: 1, to: n })
    check('edit_cross_reference puts its label and number in', !pointed.error && /Table 1$/m.test(pointed.text), pointed.text)
    const known = await refs('edit_cross_reference', {})
    check('…and lists what there is', known.text.includes(`Table captions:\n- [${n}] Table 1: What dishes cost`), known.text)
    const relabeled = await refs('edit_caption', { paragraph: n, label: 'Menu', numbers: 'A' })
    const updated = await refs('update_fields', {})
    const followed = (await codex.call('read_document', { document: docId })).text
    check('update_fields brings the reference up to date', /Updated 1 cross-reference of 1/.test(updated.text) && /Menu A$/m.test(followed), `${relabeled.text}\n${updated.text}\n${followed}`)
    const marked = await refs('edit_bookmark', { name: 'Top', paragraph: 1 })
    const bad = await refs('edit_bookmark', { name: 'two words', paragraph: 1 })
    check('edit_bookmark puts one on, by a name Word takes', !marked.error && bad.error, `${marked.text}\n${bad.text}`)
    const listed = await refs('insert_contents', { after: 1, captions: 'menu' })
    const contents = (await codex.call('read_document', { document: docId })).text
    check('insert_contents lists the captions', !listed.error && /Menu A: What dishes cost.*1$/m.test(contents), contents)
    const noIndex = await refs('edit_index', { paragraph: 1 })
    check('there’s no tool to build an index', noIndex.error, noIndex.text)
    const source = await refs('edit_source', { authors: ['Baker, Anna'], fields: { Title: 'The Art of Pizza', Year: '2010' } })
    const tag = /Added the source (Bak10\w*):/.exec(source.text)?.[1]
    const cited = await refs('edit_citation', { paragraph: 1, sources: [tag], pages: '5' })
    check('edit_source and edit_citation cite a source', /: Baker, A\. \(2010\)/.test(source.text) && /\(Baker, 2010, p\. 5\)$/m.test(cited.text), `${source.text}\n${cited.text}`)
    const restyled = await refs('edit_citation', { style: 'mla' })
    const listedSources = await refs('edit_citation', {})
    const sources = await refs('insert_contents', { after: 1, bibliography: 'Works Cited' })
    check('…in another style, with a bibliography', !restyled.error && !sources.error && listedSources.text.includes(`- ${tag}: Baker, Anna. The Art of Pizza. 2010.\nStyle: MLA.`), `${restyled.text}\n${listedSources.text}\n${sources.text}`)
    const astray = await refs('edit_citation', { paragraph: 1, after_text: 'Menu', remove: true })
    check('…and doesn’t take out one that’s further on', astray.error && /no citation there/.test(astray.text), astray.text)
    const dropped = await refs('edit_citation', { paragraph: 1, remove: true })
    check('…and takes one out', !dropped.error && !dropped.text.includes('(Baker'), dropped.text)
    for (let i = 0; i < 11; i++) await codex.call('undo', { document: docId })
    const back = (await codex.call('read_document', { document: docId })).text
    const words = (t) => t.split('\n').filter((l) => l.startsWith('[')).join('\n')
    check('undo takes each back', words(back) === words(asIs), back)
  }
  await codex.call('edit_table', { document: docId, paragraph: cellPara, action: 'add_row_below' })
  await codex.call('edit_table', { document: docId, paragraph: cellPara, alt_text: 'What dishes cost' })
  const afterRow = (await codex.call('read_document', { document: docId })).text
  check('the new row reads back', /row 3, column 2\)/.test(afterRow), afterRow)
  check('…and the table’s alt text', afterRow.includes('(in a table, row 1, column 1) (the table’s alt text “What dishes cost”)'), afterRow)
  const resized = await codex.call('edit_table', { document: docId, paragraph: cellPara, column_widths: [1.5, 2.5], repeat_header: true })
  const sizes = await codex.call('edit_table', { document: docId, paragraph: cellPara })
  check('edit_table sets column widths', !resized.error && /1\.5, 2\.5 inches wide/.test(sizes.text), `${resized.text}\n${sizes.text}`)
  const merged = await codex.call('edit_table', { document: docId, paragraph: cellPara, merge_to: cellPara + 1 })
  const alone = await codex.call('edit_table', { document: docId, paragraph: cellPara, merge_to: 1 })
  check('…and merges cells of one table', !merged.error && !!alone.error && /isn’t in the same table/.test(alone.text), `${merged.text}\n${alone.text}`)
  for (let i = 0; i < 2; i++) await codex.call('undo', { document: docId })
  await codex.call('add_picture', { document: docId, after: 2, data: await png(600, 300, '#27ae60', 'Basil'), width: 300 })
  await codex.call('edit_picture', { document: docId, paragraph: 3, width: 300 })
  await codex.call('edit_picture', { document: docId, paragraph: 3, right: 0.5 })
  const described = await codex.call('edit_picture', { document: docId, paragraph: 3, alt_text: 'A sprig of basil' })
  check('edit_picture sets alt text', !described.error && /alt text “A sprig of basil”/.test(described.text), described.text)
  // How text goes around it, and shapes.
  {
    const wrapped = await codex.call('edit_picture', { document: docId, paragraph: 3, wrap: 'square', wrap_side: 'left', x: 400, y: 300, outline: '#1F4E79', outline_width: 2 })
    check('edit_picture has text go around a picture', !wrapped.error && /at x 400, y 300 on page 1/.test(wrapped.text), wrapped.text)
    const smaller = await codex.call('edit_picture', { document: docId, paragraph: 3, width: 75 })
    check('…which can still be resized', !smaller.error && /is 75 × 75 pixels/.test(smaller.text), smaller.text)
    const cropped = await codex.call('edit_picture', { document: docId, paragraph: 3, top: 0.2 })
    check('…and cropped, where it is', !cropped.error && /is 75 × 60 pixels at x 400, y 315 .*cropped 20% top, 50% right/.test(cropped.text), cropped.text)
    await codex.call('undo', { document: docId })
    const textBox = await codex.call('insert_shape', { document: docId, paragraph: 1, text: 'Closed on\nMondays', bold: true, fill: '#FFF2CC', x: 480, y: 110, width: 160 })
    check('insert_shape adds a text box', !textBox.error && /is 160 × \d+ pixels at x 480, y 110/.test(textBox.text), textBox.text)
    await codex.call('undo', { document: docId })
    const undone = await codex.call('edit_picture', { document: docId, paragraph: 1, text: 'Open' })
    check('…as one change', undone.error && /has no picture/.test(undone.text), undone.text)
    await codex.call('redo', { document: docId })
    const told = await codex.call('edit_picture', { document: docId, paragraph: 1, text: 'Open daily', kind: 'rounded rectangle', effects: { shadow: 'bottom right' } })
    const refused = await codex.call('edit_picture', { document: docId, paragraph: 1, part: 1, fill: '#FF0000' })
    const file = await settled(() => a.page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }).then(async (b) => (await JSZip.loadAsync(Buffer.from(b))).file('word/document.xml').async('string')), (x) => x.includes('Open daily'))
    check('edit_picture changes a shape’s text, kind and effects', !told.error && /Open daily/.test(file) && !/Mondays/.test(file) && /roundRect/.test(file) && /outerShdw/.test(file) && /<w:b\/>/.test(file), told.text)
    check('…and says when something isn’t a group', refused.error && /isn’t a group/.test(refused.text), refused.text)
    const inline = await codex.call('edit_picture', { document: docId, paragraph: 3, wrap: 'in_line', width: 120 })
    check('…and puts a picture back in the text, resized', !inline.error && /120 × 120 pixels/.test(inline.text), inline.text)
    const starred = async () => {
      const b = await a.page.evaluate(async () => [...(await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes())])
      return (await JSZip.loadAsync(Buffer.from(b))).file('word/document.xml').async('string')
    }
    const extra = await codex.call('insert_shape', { document: docId, paragraph: 2, kind: 'star', fill: { picture: { data: 'iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAEklEQVR4nGM4kWaMBzGMSuNAAJASY0nM7qO/AAAAAElFTkSuQmCC' } } })
    check('insert_shape fills one with a picture', !extra.error && (await settled(starred, (x) => x.includes('star5'))).includes('<a:blipFill'), extra.text)
    const taken = await codex.call('edit_picture', { document: docId, paragraph: 2, delete: true })
    const left = await codex.call('edit_picture', { document: docId, paragraph: 2, delete: true })
    check('…and takes a shape out', !extra.error && !taken.error && left.error, `${extra.text}\n${taken.text}\n${left.text}`)
  }
  const page = await codex.call('view_document', { document: docId, page: 1 })
  check('view_document gives a picture of a page', page.images.length === 1 && /Page 1 of 1/.test(page.text), page.text)
  if (shots) writeFileSync(`${shots}/agent-view-page.jpg`, Buffer.from(page.images[0].data, 'base64'))
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Green curry'))
  const waitW = codex.call('wait_for_changes', { document: docId, seconds: 15 })
  await new Promise((r) => setTimeout(r, 1000))
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.press('Home')
  await a.page.keyboard.type('Our ')
  const heardW = await waitW
  check('wait_for_changes says which Word paragraphs changed', heardW.text.includes('Ada changed it') && /Paragraph 1 is now:\n\[1\] Our (\[picture\])?Menu/.test(heardW.text), heardW.text)
  if (shots) await a.page.screenshot({ path: `${shots}/agent-word-host.png` })

  // ── Excel
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  await shareActive(a.page, 'Ada')
  const book = /\.xlsx {2}document: "([^"]+)"/.exec((await codex.call('list_documents')).text)?.[1]
  await codex.call('write_cells', { document: book, cells: { A1: 'Dish', B1: 'Price', A2: 'Pad thai', B2: '12', A3: 'Curry', B3: '14', B4: '=SUM(B2:B3)' } })
  {
    // B4 has the sum. Nothing of a call that would type over it is done until the agent confirms.
    const write = (cells, confirm) => codex.call('write_cells', { document: book, cells, ...(confirm === undefined ? {} : { confirm }) })
    const shows = async () => /^[AB]4: .*/m.exec((await codex.call('read_document', { document: book, range: 'A4:B4' })).text)?.[0]
    const refused = await write({ A4: 'Total', B4: '26' })
    const stayed = await shows()
    check('write_cells doesn’t type over a formula, and names it', refused.error && /Nothing was written\..*: B4 =SUM\(B2:B3\)\. .*confirm: true/.test(refused.text) && stayed === 'B4: =SUM(B2:B3) → 26', `${refused.text}\n${stayed}`)
    const unsure = await write({ B4: '26' }, false)
    const another = await write({ B2: '12', B4: '=B2+B3' })
    check('…but writes another formula there, and over values', unsure.error && !another.error && /B4: =B2\+B3 → 26/.test(another.text), `${unsure.text}\n${another.text}`)
    const sure = await write({ A4: 'Total', B4: '26' }, true)
    check('…and the value once it’s confirmed', !sure.error && /Wrote 2 cells\..*\nNow: A4: Total \| B4: 26$/.test(sure.text), sure.text)
    const emptied = await write({ A4: '', B4: '=SUM(B2:B3)' })
    const batched = await codex.call('batch', { document: book, calls: [{ tool: 'write_cells', arguments: { cells: { B4: '0' } } }] })
    // A table fills its formula in the rows it takes in, so there isn't one yet when the call comes.
    await codex.call('add_sheet', { document: book, name: 'Orders' })
    const order = (cells, more) => codex.call('write_cells', { document: book, sheet: 'Orders', cells, ...more })
    await order({ A1: 'Qty', B1: 'Price', C1: 'Total', A2: '2', B2: '3', C2: '=A2*B2', A3: '4', B3: '5', C3: '=A3*B3', E1: '=A2*2' })
    await settled(() => a.page.evaluate(() => window.__sheets.sheets.length), (n) => n === 2)
    await settled(() => a.page.evaluate(() => JSON.parse(window.__sheets.doc.cell(1, 2, 2)).display), (v) => v === '20')
    await a.page.evaluate(() => window.__sheets.run({ cmd: 'createTable', sheet: 1, range: { r0: 0, c0: 0, r1: 2, c1: 2 } }))
    const orders = async () => (await codex.call('read_document', { document: book, sheet: 'Orders' })).text
    await settled(orders, (text) => text.includes('Tables:'))
    const row = await order({ A4: '6', B4: '7', C4: '42', A5: '8', B5: '9', C5: '72' })
    check('…nor over those its table would fill in', row.error && /C4 =A4\*B4 \(which its table fills in, so leave it out\) \| C5 =A5\*B5/.test(row.text) && !/A4: /.test(await orders()), row.text)
    const beside = await order({ E3: 'Notes', E4: 'x', E5: 'Sum', C5: '16' })
    check('…but takes a value a table doesn’t reach', !beside.error && /C5: 16/.test(beside.text), beside.text)
    await order({ E3: '', E4: '', E5: '', C5: '' })
    const filled = await order({ A4: '6', B4: '7' })
    check('…which it does when they’re left out', !filled.error && /C4: =A4\*B4 → 42/.test(await orders()), filled.text)
    await codex.call('format_cells', { document: book, sheet: 'Orders', range: 'E1', number_format: '@' })
    const asText = await order({ E1: '=A2*3' })
    check('…nor a formula where it would only be text', asText.error && /E1 =A2\*2 \(formatted as text/.test(asText.text), asText.text)
    await codex.call('delete_sheet', { document: book, sheet: 'Orders' })
    check('…and a batch is no way around it', !emptied.error && /B4 =SUM\(B2:B3\)/.test(batched.text) && (await shows()) === 'B4: =SUM(B2:B3) → 26', batched.text)
  }
  const head = await codex.call('format_cells', { document: book, range: 'A1:B1', bold: true, fill: '#DDEBF7', borders: 'bottom' })
  check('format_cells formats', !head.error, head.text)
  const isBold = (cell) => JSON.stringify(cell).includes('true')
  const bold = await settled(() => a.page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0))), isBold)
  check('the host gets the format', isBold(bold), JSON.stringify(bold))
  // Another cell's format, with a change of its own, is one edit, and never goes past the range.
  const outside = await codex.call('format_cells', { document: book, range: 'D1', like: 'A1:B2' })
  await codex.call('format_cells', { document: book, range: 'D1:E1', like: 'A1', bold: false })
  const d1 = () => a.page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 3)))
  const copied = await settled(d1, (c) => c.fill === '#DDEBF7' && !c.bold)
  await codex.call('undo', { document: book })
  const plain = await settled(d1, (c) => !c.fill)
  check('format_cells copies a format with `like`, as one edit within the range', outside.error && copied.fill === '#DDEBF7' && !copied.bold && !plain.fill, `${outside.text}\n${JSON.stringify([copied, plain])}`)
  await codex.call('format_cells', { document: book, range: 'B3', number_format: '0.0' })
  await codex.call('write_cells', { document: book, cells: { B3: '14.125' } })
  const joined = await codex.call('format_cells', { document: book, range: 'A3:B4', merge: true })
  for (let i = 0; i < 3; i++) await codex.call('undo', { document: book })
  check('merging tells the agent what it dropped', /kept only A3 and dropped what the other cells had: B3: 14\.125 \| B4: =SUM\(B2:B3\)$/.test(joined.text), joined.text)
  const noted = await codex.call('comment_cell', { document: book, cell: 'B1', text: 'Which year?' })
  await a.page.locator('.view[data-active="true"] .comment', { hasText: 'Which year?' }).waitFor()
  await codex.call('comment_cell', { document: book, cell: 'B1', action: 'reply', text: 'Found it: 2026' })
  const taken = await codex.call('comment_cell', { document: book, cell: 'B1', text: 'Again' })
  const resolved = await codex.call('comment_cell', { document: book, cell: 'B1', action: 'resolve' })
  const listed = (await codex.call('read_document', { document: book })).text
  check('comment_cell comments, answers and resolves, and everyone sees it', !noted.error && taken.error && /Now: B1 \(resolved\) Codex: Which year\? \/ Codex: Found it: 2026/.test(resolved.text) && listed.includes('- B1 (resolved) Codex: Which year?'), `${noted.text}\n${taken.text}\n${resolved.text}`)
  const looks = await codex.call('format_cells', { document: book, range: 'G1', color: 'accent2', fill: { gradient: ['accent1+40', '#FFFFFF'], from: 'center' }, borders: 'diagonal_up', border_color: 'tx1', shrink: true, number_format: '0.0 kg' })
  const unreadable = await codex.call('format_cells', { document: book, range: 'G1', number_format: '0 "kg' })
  const looked = await a.page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 6)))
  check('format_cells gives cells every look the inspector does', !looks.error && unreadable.error && looked.color.endsWith('@accent2') && looked.gradient?.from === 'center' && looked.gradient.stops[0][1].endsWith('@accent1+40') && looked.diagonalUp && looked.borderColor.endsWith('@dk1') && looked.shrink && looked.numberFormat === '0.0 "kg"', `${looks.text}\n${unreadable.text}\n${JSON.stringify(looked)}`)

  await codex.call('write_cells', { document: book, cells: { G2: 'CO2 and H2O' } })
  const lowered = await codex.call('format_cells', { document: book, range: 'G2', part: '2', subscript: true })
  const number = await codex.call('format_cells', { document: book, range: 'B2', part: '1', bold: true })
  const parts = await a.page.evaluate(() => window.__sheets.cellText(0, 1, 6).runs?.map((r) => r.text + (r.look.vert ?? '')).join('|'))
  check('format_cells formats part of a cell’s text', !lowered.error && number.error && parts === 'CO|2sub| and H|2sub|O', `${lowered.text}\n${number.text}\n${parts}`)

  await a.page.evaluate(() => window.__sheets.run({ cmd: 'format', sheet: 0, range: { r0: 1, c0: 7, r1: 1, c1: 7 }, patch: { locked: false } }))
  await a.page.evaluate(async () => {
    await window.__sheets.loadCommands()
    window.__sheets.run({ cmd: 'protect', sheet: 0, draft: { on: true, allows: ['selectLockedCells', 'selectUnlockedCells'] } })
  })
  // The agent has its own copy of the workbook, which hears of the protection a moment later.
  const saysProtected = async () => (await codex.call('read_document', { document: book })).text.includes('The sheet is protected')
  await settled(saysProtected, (on) => on)
  const locked = await codex.call('write_cells', { document: book, cells: { A1: 'x' } })
  const unlocked = await codex.call('write_cells', { document: book, cells: { H2: 'y' } })
  const unformatted = await codex.call('format_cells', { document: book, range: 'H2', bold: true })
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'protect', sheet: 0, draft: { on: false } }))
  await settled(saysProtected, (on) => !on)
  check('a protected sheet takes from agents only what it allows', locked.error && /protected/.test(locked.text) && !unlocked.error && unformatted.error, `${locked.text}\n${unlocked.text}\n${unformatted.text}`)

  await codex.call('edit_name', { document: book, name: 'Prices', refers_to: 'B2:B3' })
  const renamed = await codex.call('edit_name', { document: book, name: 'Prices', rename_to: 'Costs' })
  const badName = await codex.call('edit_name', { document: book, name: 'B2', refers_to: 'B2' })
  await codex.call('edit_sheet', { document: book, sheet: 'Sheet1', right_to_left: true })
  const [ranges, turned] = await a.page.evaluate(() => [window.__sheets.definedNames(), window.__sheets.geometryOf(0).info.rtl])
  await codex.call('edit_sheet', { document: book, sheet: 'Sheet1', right_to_left: false })
  check('edit_name names a range, and edit_sheet turns a sheet', !renamed.error && badName.error && turned && ranges[0]?.name === 'Costs' && ranges[0].refers === 'Sheet1!$B$2:$B$3', `${renamed.text}\n${badName.text}\n${JSON.stringify([ranges, turned])}`)

  const linked = await codex.call('format_cells', { document: book, range: 'A1', link: 'example.com/plan' })
  const badLink = await codex.call('format_cells', { document: book, range: 'A1', link: 'javascript:alert(1)' })
  const withLink = (await codex.call('read_document', { document: book })).text
  check('format_cells links a cell, and only to what Writan opens', !linked.error && badLink.error && /A1: [^|]*\(links to https:\/\/example\.com\/plan\)/.test(withLink), `${linked.text}\n${badLink.text}\n${withLink.slice(0, 200)}`)
  const ins = await codex.call('insert_rows_columns', { document: book, row: 2 })
  const moved4 = (await codex.call('read_document', { document: book })).text
  check('insert_rows_columns inserts a row, and formulas follow', !ins.error && /B5: =SUM\(B3:B4\)/.test(moved4), moved4)
  const delr = await codex.call('delete_rows_columns', { document: book, rows: '2' })
  const back = (await codex.call('read_document', { document: book })).text
  check('delete_rows_columns deletes it again', !delr.error && /B4: =SUM\(B2:B3\)/.test(back), back)
  const charts = () => a.page.evaluate(() => window.__sheets.chartsOf(0).length)
  const chart = await codex.call('add_chart', { document: book, range: 'A1:B3', kind: 'column' })
  check('add_chart adds a chart', !chart.error && (await settled(charts, (count) => count === 1)) === 1, chart.text)
  const titled = await codex.call('edit_chart', { document: book, chart: 1, title: 'Prices', x_title: 'Dish', y_title: 'Price', legend: 'bottom' })
  check('edit_chart sets the title, axis titles and legend', !titled.error && /“Prices”/.test(titled.text), titled.text)
  const colored = await codex.call('edit_chart', { document: book, chart: 1, colors: ['#E5007E'] })
  check('edit_chart sets a series color', !colored.error && /#E5007E/i.test(colored.text), colored.text)
  const fitted = await codex.call('edit_chart', { document: book, chart: 1, series: { number: 1, trendlines: [{ kind: 'linear', equation: true }], error_bars: [{ amount: 'percent', value: 10 }] } })
  check('edit_chart fits a trendline and adds error bars', !fitted.error && /linear trendline, y = .*; error bars of 10%/.test(fitted.text), fitted.text)
  const priceless = await codex.call('edit_chart', { document: book, chart: 1, kind: 'stock' })
  check('and says what a stock chart takes', priceless.error && /three to five series/.test(priceless.text), priceless.text)
  const sparks = await codex.call('edit_sparklines', { document: book, range: 'H1:H3', data: 'A1:B3', kind: 'column', color: '#E5007E', marks: { high: '#00B050' }, min: 0, max: 'group' })
  check('edit_sparklines adds sparklines', !sparks.error && /column in H1:H3 of A1:B3, color #E5007E, marks high #00B050, from 0 to group/.test(sparks.text), sparks.text)
  const noSparks = await codex.call('edit_sparklines', { document: book, range: 'H1:H3', delete: true })
  check('and deletes them', !noSparks.error && (await a.page.evaluate(() => window.__sheets.sparksOf(0).length)) === 0, noSparks.text)
  {
    const png = await a.page.evaluate(() => { const c = Object.assign(document.createElement('canvas'), { width: 80, height: 40 }); c.getContext('2d').fillRect(0, 0, 80, 40); return c.toDataURL('image/png').split(',')[1] })
    const placed = await codex.call('add_picture', { document: book, cell: 'J2', data: png, width: 120, alt_text: 'Our logo' })
    const logoId = Number(/picture (\d+)/.exec(placed.text)?.[1])
    check('add_picture puts one on the sheet', !placed.error && /at J2 .*120 × 60 pixels, alt text “Our logo”/.test(placed.text), placed.text)
    const framed = await codex.call('edit_sheet_shape', { document: book, shape: logoId, outline: '#C00000', outline_width: 2, width: 60, crop: { left: 0.5 }, with_cells: 'stay' })
    const noSuch = await codex.call('edit_sheet_shape', { document: book, shape: 999, rotation: 20 })
    check('edit_sheet_shape restyles and crops it', !framed.error && /cropped 50% 0% 0% 0%/.test(framed.text) && noSuch.error, `${framed.text}\n${noSuch.text}`)
    const sheetText = await codex.call('read_document', { document: book })
    const unframed = await codex.call('edit_sheet_shape', { document: book, shape: logoId, delete: true })
    check('read_document lists it, and it can be deleted', sheetText.text.includes(`picture ${logoId}`) && !unframed.error && !(await a.page.evaluate(() => window.__sheets.picturesOf(0).length)), unframed.text)
    const note = await codex.call('add_sheet_shape', { document: book, kind: 'text box', cell: 'J2', text: 'Closed on Monday\nOpen on Tuesday', bold: true, fill: '#FFF2CC' })
    const oval = await codex.call('add_sheet_shape', { document: book, kind: 'oval', x: 700, y: 200, width: 90, height: 60 })
    const [noteId, ovalId] = [note, oval].map((r) => Number(/(\d+)/.exec(r.text)?.[1]))
    check('add_sheet_shape adds a text box and a shape', !note.error && !oval.error && /text box \d+ .*at J2 .*says “Closed on Monday\nOpen on Tuesday”/.test(note.text) && /shape \d+ .*90 × 60 pixels/.test(oval.text), `${note.text}\n${oval.text}`)
    const lineText = await codex.call('add_sheet_shape', { document: book, kind: 'line', text: 'no' })
    const unknown = await codex.call('add_sheet_shape', { document: book, kind: 'teapot' })
    check('and says what it can’t', lineText.error && unknown.error, `${lineText.text}\n${unknown.text}`)
    const written = await codex.call('edit_sheet_shape', { document: book, shape: ovalId, kind: 'hexagon', text: 'Sale', size: 14 })
    const grouped = await codex.call('edit_sheet_shape', { document: book, shape: ovalId, group_with: [noteId] })
    const groupId = Number(/group (\d+)/.exec(grouped.text)?.[1])
    const onSheet = () => a.page.evaluate(() => window.__sheets.picturesOf(0).length)
    check('edit_sheet_shape writes in one and groups them', !written.error && /says “Sale”/.test(written.text) && !grouped.error && (await settled(onSheet, (n) => n === 1)) === 1, `${written.text}\n${grouped.text}`)
    const parted = await codex.call('edit_sheet_shape', { document: book, shape: groupId, ungroup: true })
    check('and takes them apart', !parted.error && (await settled(onSheet, (n) => n === 2)) === 2, parted.text)
    for (const shape of [noteId, ovalId]) await codex.call('edit_sheet_shape', { document: book, shape, delete: true })
  }
  await codex.call('edit_chart', { document: book, chart: 1, series: { number: 1, trendlines: [], error_bars: [] } })
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'createTable', sheet: 0, range: { r0: 40, c0: 0, r1: 41, c1: 1 } }))
  await settled(async () => (await codex.call('read_document', { document: book })).text, (text) => text.includes('Table1'))
  const named = await codex.call('edit_sheet_table', { document: book, table: 'Table1', name: 'Dishes', alt_text: 'What dishes cost' })
  const tables = await settled(() => a.page.evaluate(() => JSON.parse(window.__sheets.doc.tables(0))), ([t]) => t.name === 'Dishes')
  check('edit_sheet_table renames a table and gives it alt text', !named.error && /Dishes, A41:B42, TableStyleMedium2, alt text “What dishes cost”/.test(named.text) && tables[0].alt.text === 'What dishes cost', named.text)
  check('…and read_document lists it', (await codex.call('read_document', { document: book })).text.includes('Tables:\n- Dishes, A41:B42, TableStyleMedium2, alt text “What dishes cost”'))
  const totaled = await codex.call('edit_sheet_table', { document: book, table: 'Dishes', style: 'tablestylelight9', total_row: true, banded_rows: false })
  const noStyle = await codex.call('edit_sheet_table', { document: book, table: 'Dishes', style: 'Fancy' })
  check('edit_sheet_table changes a table’s style and rows', /Dishes, A41:B43, TableStyleLight9, with a total row/.test(totaled.text) && noStyle.error, `${totaled.text}\n${noStyle.text}`)
  await codex.call('edit_sheet_table', { document: book, table: 'Dishes', total_row: false })
  const under = await codex.call('write_cells', { document: book, cells: { A41: 'Typed over', A43: 'In the way' } })
  check('a table takes in what an agent writes under it, and says so', /Wrote 2 cells\. The table Dishes is A41:B43 now\./.test(under.text), under.text)
  // What was written stays, under the table.
  await codex.call('undo', { document: book })
  const stuck = await codex.call('edit_sheet_table', { document: book, table: 'Dishes', name: 'Meals', total_row: true })
  check('…and nothing of what it’s asked for when a part can’t be done', stuck.error && /Dishes, A41:B42/.test((await codex.call('read_document', { document: book })).text), stuck.text)
  // A PivotTable, on a sheet of its own.
  const orders = [['Dish', 'Day', 'Sold'], ['Curry', 'Mon', 4], ['Curry', 'Tue', 6], ['Soup', 'Mon', 3], ['Soup', 'Tue', 1]]
  await codex.call('write_cells', { document: book, cells: Object.fromEntries(orders.flatMap((row, r) => row.map((v, c) => [`${'ABC'[c]}${60 + r}`, String(v)]))) })
  const pivot = await codex.call('edit_pivot_table', { document: book, source: 'Sheet1!A60:C64', name: 'Sold', rows: ['Dish'], columns: ['Day'], values: [{ field: 'Sold', name: 'Total' }], sort: { field: 'Dish', order: 'descending', by: 'Total' }, style: 'PivotStyleMedium2' })
  const pivotOn = /on ([^:]+): Sold/.exec(pivot.text)?.[1]
  check('edit_pivot_table makes a PivotTable', !pivot.error && /rows Dish; columns Day; values “Total” \(sum of Sold\)/.test(pivot.text), pivot.text)
  const pivotText = async () => (await codex.call('read_document', { document: book, sheet: pivotOn })).text
  const made = await pivotText()
  check('…which read_document shows, worked out', /A5: Curry \| B5: 4 \| C5: 6 \| D5: 10/.test(made) && /PivotTables:\n- Sold, A3:D7, of Sheet1!A60:C64/.test(made), made)
  const shownPivot = await settled(() => a.page.evaluate(() => { const e = window.__sheets; const s = e.sheets.findIndex((_, i) => e.doc.pivotIn(i, 0, 0, 99, 99) > 0); return s < 0 ? '' : JSON.parse(e.doc.cell(s, 4, 3)).display }), (v) => v === '10')
  check('…and the host has it', shownPivot === '10', shownPivot)
  const over = await codex.call('write_cells', { document: book, sheet: pivotOn, cells: { B5: '9' } })
  check('its cells can’t be typed over', over.error && /edit_pivot_table/.test(over.text), over.text)
  await codex.call('edit_pivot_table', { document: book, name: 'Sold', show_items: { Day: ['Tue'] }, form: 'tabular' })
  check('edit_pivot_table changes it', /A6: Soup \| B6: 1 \| C6: 1/.test(await pivotText()), await pivotText())
  await codex.call('undo', { document: book })
  check('…and one undo takes that back', /A6: Soup \| B6: 3 \| C6: 1 \| D6: 4/.test(await pivotText()), await pivotText())
  const noField = await codex.call('edit_pivot_table', { document: book, name: 'Sold', rows: ['Dishes'] })
  check('it says which fields there are', noField.error && /Fields: Dish, Day, Sold/.test(noField.text), noField.text)
  const half = await codex.call('edit_pivot_table', { document: book, source: 'Sheet1!A60:C64', name: 'Half', rows: ['Dish'], columns: ['Nothing'] })
  check('…and leaves nothing of a request it can’t finish', half.error && !/Half/.test((await codex.call('read_document', { document: book })).text) && !/Sheet3/.test(half.text), half.text)
  const noPivot = await codex.call('edit_pivot_table', { document: book, name: 'Sold', delete: true })
  check('…and deletes it', !noPivot.error && !/PivotTables:/.test(await pivotText()), noPivot.text)
  await codex.call('delete_sheet', { document: book, sheet: pivotOn })
  // Slicers, for a table.
  {
    // By the name typed over its header.
    const buttons = await codex.call('edit_slicer', { document: book, of: 'Dishes', fields: ['Typed over'] })
    const added = /“([^”]+)”/.exec(buttons.text)?.[1]
    const sliced = async () => (await codex.call('read_document', { document: book })).text
    check('edit_slicer adds one, which read_document lists', !buttons.error && (await sliced()).includes(`slicer “${added}” for Typed over of Dishes`), buttons.text)
    const styled = await codex.call('edit_slicer', { document: book, name: added, caption: 'Pick', columns: 2, x: 500, y: 20 })
    const host = await settled(() => a.page.evaluate(() => window.__sheets.slicersOf(0)[0]?.caption), (c) => c === 'Pick')
    check('…changes it, for the host too', !styled.error && host === 'Pick', styled.text)
    const noItem = await codex.call('edit_slicer', { document: book, name: added, show_items: ['Nothing like it'] })
    check('…says which items there are', noItem.error && /It has/.test(noItem.text), noItem.text)
    const off = await codex.call('edit_slicer', { document: book, name: added, delete: true })
    check('…and deletes it', !off.error && !/Slicers and timelines/.test(await sliced()), off.text)
  }
  const plainChart = await codex.call('edit_chart', { document: book, chart: 1, decorative: true })
  check('edit_chart marks a chart decorative', !plainChart.error && /, decorative/.test(plainChart.text), plainChart.text)
  const isChanged = (c) => c.title === 'Prices' && c.cat === 'Dish' && c.val === 'Price' && c.legend === 'bottom' && c.color === '#E5007E'
  const readChart = () => a.page.evaluate(() => {
    const c = window.__sheets.chartsOf(0)[0]
    return { title: c.title, cat: c.catTitle, val: c.valTitle, legend: c.legend, color: c.series[0]?.color }
  })
  const hostChart = await settled(readChart, isChanged)
  check('the host sees the chart change', isChanged(hostChart), JSON.stringify(hostChart))
  const hid = await codex.call('resize_rows_columns', { document: book, columns: 'C:D', hidden: true })
  const without = await codex.call('read_document', { document: book })
  check('resize_rows_columns hides columns, and reading says so', !hid.error && /Hidden columns: C:D\./.test(without.text), without.text)
  await codex.call('resize_rows_columns', { document: book, columns: 'C:D', hidden: false })
  check('and shows them', !/Hidden columns/.test((await codex.call('read_document', { document: book })).text))
  const bundled = await codex.call('group_rows_columns', { document: book, rows: '6:8', group: true, folded: true })
  check('group_rows_columns groups rows and folds them', !bundled.error && /now: 6:8 \(folded\)/.test(bundled.text), bundled.text)
  const outlined = (await codex.call('read_document', { document: book })).text
  check('and reading says so', /Groups of rows: 6:8 \(folded\)\./.test(outlined), outlined)
  const apart = await codex.call('group_rows_columns', { document: book, rows: '6:8', group: false })
  check('and takes them apart', !apart.error && /No rows are grouped/.test(apart.text), apart.text)
  const paged = await codex.call('page_setup', { document: book, orientation: 'landscape', fit_wide: 1, print_area: 'A1:B9', repeat_rows: '1', row_breaks: [5], footer: { center: 'Page &[Page]' } })
  check('page_setup changes how a sheet prints', !paged.error && /landscape, fitted to 1 page across/.test(paged.text) && /Print area: A1:B9/.test(paged.text), paged.text)
  const setup = await settled(() => a.page.evaluate(() => window.__sheets.pageSetup(0)), (s) => s.landscape)
  check('and the host sees it', setup.area === 'A1:B9' && setup.fit?.join() === '1,0' && setup.rowBreaks.join() === '4' && setup.titleRows?.join() === '0,1' && setup.texts.usual[1] === '&CPage &P', JSON.stringify(setup))
  const onPaper = await codex.call('page_setup', { document: book, black_and_white: true, errors: 'dashes', comments: 'at_end', show_page_ends: false, header: { left: [{ text: 'Sales', bold: true, size: 14, color: '#c00000' }, { text: '2', superscript: true, strikethrough: true }, { text: ' &[Date]' }] } })
  check('it says how things look on paper', !onPaper.error && /black and white/.test(onPaper.text) && /comments at the end/.test(onPaper.text) && /errors as --/.test(onPaper.text) && /doesn’t show where pages end/.test(onPaper.text), onPaper.text)
  const mark = await codex.call('add_picture', { document: book, place: 'footer_right', data: 'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAECAIAAAA8r+mnAAAAEklEQVR42mP8z8BQz0AEYBxVSF+FAP5FDvcfRYWgAAAAAElFTkSuQmCC', width: 96 })
  check('add_picture puts a picture in a footer', !mark.error && /footer, right/.test(mark.text) && /96 × 48/.test(mark.text), mark.text)
  const headed = await settled(() => a.page.evaluate(() => window.__sheets.pageSetup(0).texts), (t) => t.pictures.RF)
  check('and the header has Excel’s codes', headed.usual[0].includes('&KC00000&14&"-,Bold"Sales&X&S') && headed.pictures.RF?.width === 72 && headed.usual[1].includes('&R&G'), JSON.stringify(headed))
  await codex.call('page_setup', { document: book, footer: { right: 'Draft' } })
  const unpictured = await settled(() => a.page.evaluate(() => window.__sheets.pageSetup(0).texts), (t) => t.usual[1].includes('Draft'))
  check('text in place of a picture takes it out', !unpictured.pictures.RF && !unpictured.usual[1].includes('&G'), JSON.stringify(unpictured))
  const refused = await codex.call('page_setup', { document: book, print_area: 'nowhere' })
  check('page_setup says what it can’t read', refused.error && /Type cells like/.test(refused.text), refused.text)
  await codex.call('add_sheet', { document: book, name: 'Costs' })
  await codex.call('edit_sheet', { document: book, sheet: 'Costs', name: 'Suppliers' })
  await waitFor(() => window.__sheets.sheets.some((s) => s.name === 'Suppliers'))
  const replaced = await codex.call('replace_text', { document: book, find: 'Pad thai', replace: 'Pad see ew' })
  check('replace_text replaces in a workbook', !replaced.error && /Replaced in 1 cell/.test(replaced.text), replaced.text)
  const dropped = await codex.call('delete_chart', { document: book, chart: 1 })
  check('delete_chart deletes it', !dropped.error && (await settled(charts, (count) => count === 0)) === 0, dropped.text)
  await codex.call('delete_sheet', { document: book, sheet: 'Suppliers' })
  if (shots) await a.page.screenshot({ path: `${shots}/agent-sheets-host.png` })
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs)
await done(a.browser, a.logs)
