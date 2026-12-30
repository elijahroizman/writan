// The sidebars someone has after an update (upgradeSidebars in src/state/settings.ts), from the settings that older
// versions stored:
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

/** The sidebars, those by default, and the blocks of each tab that show, once `stored` was read. */
function upgraded(stored) {
  const run = spawnSync(
    process.execPath,
    [
      '--input-type=module',
      '-e',
      `import './tests/properties/ts-loader.mjs'
       const kept = new Map(${JSON.stringify(stored ? [['workspace.settings', JSON.stringify(stored)]] : [])})
       globalThis.localStorage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v), removeItem: (k) => kept.delete(k) }
       const { useSettings, defaultSidebars, INSPECTOR_BLOCKS } = await import('./src/state/settings.ts')
       const { sidebars } = useSettings.getState()
       const shows = (kind, tab) => sidebars[kind].order.filter((id) => !sidebars[kind].hidden.includes(id) && INSPECTOR_BLOCKS[kind].find((b) => b.id === id).tab === tab)
       const tabs = Object.fromEntries(['docx', 'pptx', 'xlsx'].map((kind) => [kind, { edit: shows(kind), document: shows(kind, 'document') }]))
       console.log(JSON.stringify({ sidebars, defaults: defaultSidebars(), tabs }))`,
    ],
    { cwd: root, encoding: 'utf8' },
  )
  assert.equal(run.status, 0, run.stderr)
  return JSON.parse(run.stdout)
}
const sorted = ({ order, hidden }) => ({ order, hidden: [...hidden].sort() })
const assertDefault = ({ sidebars, defaults }, kinds = ['docx', 'pptx', 'xlsx', 'pdf', 'md']) => {
  for (const kind of kinds) assert.deepEqual(sorted(sidebars[kind]), sorted(defaults[kind]), kind)
}

test('with nothing stored, every sidebar is the default', () => assertDefault(upgraded(null)))

test('sidebars nobody changed take the new default, from versions 3 and 4', () => {
  assertDefault(upgraded({ version: 3, sidebars: shownIn3 }))
  assertDefault(upgraded({ version: 4, sidebars: V4 }))
  // The nightlies before 1.2.0 that didn't hide the encoding.
  assertDefault(upgraded({ version: 4, sidebars: change(V4, 'xlsx', { hidden: V4.xlsx.hidden.filter((id) => id !== 'encoding') }) }))
})

test('blocks someone hid or showed stay so, and the rest take the new default', () => {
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
  // They were hidden by default then, not by choice, so the tab isn't empty.
  assert.deepEqual(now.tabs.xlsx.document, ['conditional', 'validation', 'sheet', 'check'])
  assertDefault(now, ['pptx'])
})

test('an order someone chose stays, with each tab’s blocks together', () => {
  const order = ['sort-filter', ...V4.xlsx.order.filter((id) => id !== 'sort-filter')]
  const { sidebars, tabs } = upgraded({ version: 4, sidebars: change(V4, 'xlsx', { order }) })
  assert.equal(sidebars.xlsx.order[0], 'sort-filter')
  assert.ok(sidebars.xlsx.order.indexOf('conditional') > sidebars.xlsx.order.indexOf('chart'), sidebars.xlsx.order.join())
  assert.equal(tabs.xlsx.document.length, 4)
})

test('in version 3 a hidden block was always a choice, and one split from it is hidden too', () => {
  const { tabs } = upgraded({ version: 3, sidebars: { ...shownIn3, docx: { ...shownIn3.docx, hidden: ['image'] }, xlsx: { order: V4.xlsx.order.filter((id) => id !== 'encoding'), hidden: ['sheet', 'validation'] } } })
  assert.ok(!tabs.docx.edit.includes('image') && !tabs.docx.edit.includes('alt-text'))
  assert.ok(!tabs.xlsx.edit.includes('encoding'))
  assert.deepEqual(tabs.xlsx.document, ['conditional', 'check'])
})

test('settings from this version are left alone', () => {
  const mine = { order: upgraded(null).defaults.xlsx.order, hidden: ['conditional'] }
  assert.deepEqual(upgraded({ version: 5, sidebars: { xlsx: mine } }).sidebars.xlsx, mine)
})
