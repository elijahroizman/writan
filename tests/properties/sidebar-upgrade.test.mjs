// The sidebars someone has after an update (upgradeSidebars in src/state/settings.ts), from the settings that older
// versions stored, and those they get when they turn on the inspector's tabs in Labs (addTabs):
//
//   node --test tests/properties/sidebar-upgrade.test.mjs
//
// Settings are read once, when the module loads, so each store is read in a process of its own.

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../', import.meta.url))
const words = (text) => text.split(' ')

// As 1.2.0 (version 4) stored them on a new install, once any setting was changed. It hid the encoding by mistake.
const V4 = {
  docx: { order: words('text paragraph spacing insert references header-footer equation image table comments linked-excel page check file'), hidden: words('spacing page check file') },
  pptx: { order: words('insert equation chart table text fill object link comments animations slide transition footers design size linked-excel present check'), hidden: words('footers size present check') },
  xlsx: {
    order: words('pivot sparklines cells alignment comments link sort-filter chart chart-axes chart-series table conditional validation rows-columns page-setup sheet encoding check file'),
    hidden: words('conditional validation rows-columns page-setup sheet check file encoding'),
  },
}
const shownIn3 = Object.fromEntries(Object.entries(V4).map(([kind, { order }]) => [kind, { order, hidden: [] }]))
const change = (store, kind, by) => ({ ...store, [kind]: { ...store[kind], ...by } })

/** The sidebars without and with tabs, those by default, and the blocks that show with tabs, once `stored` was read. */
function upgraded(stored) {
  const run = spawnSync(
    process.execPath,
    [
      '--input-type=module',
      '-e',
      `import './tests/properties/ts-loader.mjs'
       const kept = new Map(${JSON.stringify(stored ? [['workspace.settings', JSON.stringify(stored)]] : [])})
       globalThis.localStorage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v), removeItem: (k) => kept.delete(k) }
       const { useSettings, defaultSidebar, INSPECTOR_BLOCKS, TABBED_BLOCKS } = await import('./src/state/settings.ts')
       const { sidebars, labs, tabbedSidebars: before } = useSettings.getState()
       useSettings.getState().setLabs({ tabbedSidebars: true })
       const { tabbedSidebars } = useSettings.getState()
       const defaults = (all) => Object.fromEntries(Object.entries(all).map(([kind, blocks]) => [kind, defaultSidebar(blocks)]))
       const shows = (kind, tab) => tabbedSidebars[kind].order.filter((id) => !tabbedSidebars[kind].hidden.includes(id) && TABBED_BLOCKS[kind].find((b) => b.id === id).tab === tab)
       const tabs = Object.fromEntries(['docx', 'pptx', 'xlsx'].map((kind) => [kind, { edit: shows(kind), document: shows(kind, 'document') }]))
       console.log(JSON.stringify({ sidebars, labs, before, defaults: defaults(INSPECTOR_BLOCKS), tabbedSidebars, tabbedDefaults: defaults(TABBED_BLOCKS), tabs }))`,
    ],
    { cwd: root, encoding: 'utf8' },
  )
  assert.equal(run.status, 0, run.stderr)
  return JSON.parse(run.stdout)
}
const sorted = ({ order, hidden }) => ({ order, hidden: [...hidden].sort() })
const assertDefault = ({ sidebars, defaults, tabbedSidebars, tabbedDefaults }, kinds = ['docx', 'pptx', 'xlsx']) => {
  for (const kind of kinds) {
    assert.deepEqual(sorted(sidebars[kind]), sorted(defaults[kind]), kind)
    assert.deepEqual(sorted(tabbedSidebars[kind]), sorted(tabbedDefaults[kind]), `${kind} with tabs`)
  }
}

test('with nothing stored, every sidebar is the default, without tabs', () => {
  const now = upgraded(null)
  assertDefault(now)
  assert.equal(now.labs.tabbedSidebars, false)
  assert.equal(now.before, null)
})

test('sidebars nobody changed are the default, from versions 3 and 4', () => {
  assertDefault(upgraded({ version: 3, sidebars: shownIn3 }))
  assertDefault(upgraded({ version: 4, sidebars: V4 }))
  // The nightlies before 1.2.0 that didn't hide the encoding.
  assertDefault(upgraded({ version: 4, sidebars: change(V4, 'xlsx', { hidden: V4.xlsx.hidden.filter((id) => id !== 'encoding') }) }))
})

test('a sidebar someone changed in version 4 stays as it was', () => {
  const mine = { docx: { ...V4.docx, hidden: words('page check file insert') }, pptx: V4.pptx, xlsx: { order: ['sort-filter', ...V4.xlsx.order.filter((id) => id !== 'sort-filter')], hidden: words('comments encoding') } }
  const { sidebars } = upgraded({ version: 4, sidebars: mine })
  for (const kind of ['docx', 'pptx', 'xlsx']) assert.deepEqual(sidebars[kind], mine[kind])
})

test('with tabs, blocks someone hid or showed stay so, and the rest are the default', () => {
  const now = upgraded({
    version: 4,
    sidebars: {
      docx: { ...V4.docx, hidden: words('page check file insert') },
      pptx: V4.pptx,
      xlsx: { ...V4.xlsx, hidden: [...V4.xlsx.hidden, 'sort-filter'] },
    },
  })
  assert.ok(now.tabs.docx.edit.includes('spacing') && !now.tabs.docx.edit.includes('insert'), now.tabs.docx.edit.join())
  assert.ok(!now.tabs.xlsx.edit.includes('sort-filter') && now.tabs.xlsx.edit.includes('rows-columns'), now.tabs.xlsx.edit.join())
  // They were hidden by default, not by choice, so the tab isn't empty.
  for (const id of ['conditional', 'validation', 'sheet', 'check']) assert.ok(now.tabs.xlsx.document.includes(id), id)
  assertDefault(now, ['pptx'])
})

test('with tabs, an order someone chose stays, with each tab’s blocks together', () => {
  const order = ['sort-filter', ...V4.xlsx.order.filter((id) => id !== 'sort-filter')]
  const { tabbedSidebars, tabs } = upgraded({ version: 4, sidebars: change(V4, 'xlsx', { order }) })
  assert.equal(tabbedSidebars.xlsx.order[0], 'sort-filter')
  assert.ok(tabbedSidebars.xlsx.order.indexOf('conditional') > tabbedSidebars.xlsx.order.indexOf('chart'), tabbedSidebars.xlsx.order.join())
  assert.equal(tabs.xlsx.document.length, 4)
})

test('in version 3 a hidden block was always a choice, and one split from it is hidden too', () => {
  const { sidebars, tabs } = upgraded({ version: 3, sidebars: { ...shownIn3, docx: { ...shownIn3.docx, hidden: ['image', 'paragraph'] }, xlsx: { order: V4.xlsx.order.filter((id) => id !== 'encoding'), hidden: ['sheet', 'validation'] } } })
  assert.ok(sidebars.docx.hidden.includes('spacing') && sidebars.xlsx.hidden.includes('encoding'))
  // Only then: the rest of what was in Paragraph still shows for someone who hid something else.
  const other = upgraded({ version: 3, sidebars: { docx: { order: V4.docx.order.filter((id) => id !== 'spacing'), hidden: ['file'] } } })
  assert.deepEqual(other.sidebars.docx.hidden, ['file'])
  assert.ok(!tabs.docx.edit.includes('image') && !tabs.docx.edit.includes('alt-text'))
  assert.ok(!tabs.xlsx.edit.includes('encoding'))
})

test('version 5 had the tabs with no switch, so what was chosen then is for them', () => {
  const { tabbedDefaults } = upgraded(null)
  const mine = { order: tabbedDefaults.xlsx.order, hidden: ['conditional'] }
  const pdf = { order: words('sign annotate form attachments layers page edit document'), hidden: ['layers'] }
  const now = upgraded({ version: 5, sidebars: { ...tabbedDefaults, xlsx: mine, pdf } })
  for (const kind of ['docx', 'pptx', 'xlsx']) assert.deepEqual(now.sidebars[kind], now.defaults[kind])
  assert.deepEqual(now.sidebars.pdf, pdf)
  assert.deepEqual(now.tabbedSidebars.xlsx, mine)
})

test('settings from this version are left alone', () => {
  const { defaults, tabbedDefaults } = upgraded(null)
  const classic = { order: defaults.xlsx.order, hidden: ['encoding', 'cells'] }
  const tabbed = { order: tabbedDefaults.xlsx.order, hidden: ['conditional'] }
  const now = upgraded({ version: 6, sidebars: { xlsx: classic }, tabbedSidebars: { xlsx: tabbed } })
  assert.deepEqual(now.sidebars.xlsx, classic)
  assert.deepEqual(now.tabbedSidebars.xlsx, tabbed)
})
