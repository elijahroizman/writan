// Which documents agents are kept out of, as they're saved, renamed, shared and brought back (src/state/keptOut.ts).
import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { beforeEach, test } from 'node:test'

const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => void stored.set(k, String(v)), removeItem: (k) => void stored.delete(k) }
// An earlier build could store one for no tab at all.
stored.set('workspace.agentsKeptOut', JSON.stringify({ 'tab:': 'person', 'tab:a': 'person' }))
const k = await import('../../src/state/keptOut.ts')
const atStart = k.tabsKeptOut()

const sessions = {}
const sessionOf = (id) => sessions[id]
const tab = (id, path = null, more = {}) => ({ id, path, ...more })
let tabs = []
/** The open tabs are these now, as the workspace tells it. */
const now = (...next) => {
  const before = tabs
  tabs = next
  k.followTabs(tabs, before, sessionOf)
}
const out = () => tabs.filter(k.isKeptOut).map((t) => t.id).join()
const keepOut = (id) => k.letAgentsIn(tabs.find((t) => t.id === id), false, tabs, sessionOf)
const letIn = (id) => k.letAgentsIn(tabs.find((t) => t.id === id), true, tabs, sessionOf)

beforeEach(() => {
  k.useKeptOut.setState({ kept: {} })
  tabs = []
  for (const id in sessions) delete sessions[id]
})

test('only the chosen document, in each tab of its file', () => {
  now(tab('a', '/a.docx'), tab('b', '/b.docx'), tab('a2', '/a.docx'))
  keepOut('a')
  assert.equal(out(), 'a,a2')
  letIn('a2')
  assert.equal(out(), '')
  assert.equal(stored.get('workspace.agentsKeptOut'), '{}')
})

test('it is found by its file the next time', () => {
  now(tab('a', '/a.docx'))
  keepOut('a')
  now()
  now(tab('later', '/a.docx'))
  assert.equal(out(), 'later')
})

test('a first save, Save As and a new name keep it', () => {
  now(tab('a'))
  keepOut('a')
  now(tab('a', '/a.docx'))
  now(tab('a', '/copy.docx'))
  assert.ok(k.isFileKeptOut('/a.docx') && k.isFileKeptOut('/copy.docx'))
  k.moveKeptOut('/copy.docx', '/new.docx')
  now(tab('a', '/new.docx'))
  assert.ok(k.isFileKeptOut('/new.docx') && !k.isFileKeptOut('/copy.docx'))
  // Also one that isn't open.
  now()
  k.moveKeptOut('/new.docx', '/newer.docx')
  assert.ok(k.isFileKeptOut('/newer.docx') && !k.isFileKeptOut('/new.docx'))
})

test('what is made from it starts out the same, and is its own after', () => {
  now(tab('a', '/a.docx'))
  keepOut('a')
  now(...tabs, tab('version', null, { near: '/a.docx' }), tab('picture', null, { embeddedIn: 'a' }), tab('other', null, { near: '/b.docx' }))
  assert.equal(out(), 'a,version,picture')
  letIn('version')
  now(...tabs, tab('b', '/b.docx'))
  assert.equal(out(), 'a,picture')
  letIn('a')
  assert.equal(out(), '')
  keepOut('a')
  assert.equal(out(), 'a,picture')
})

test('a document without a file comes back by its tab or its session', () => {
  now(tab('a'), tab('b'))
  keepOut('a')
  sessions.b = 's1'
  keepOut('b')
  k.pruneKeptOut(['a'])
  tabs = []
  k.copyKeptOut({ tab: 'a' }, { tab: 'a-again' })
  for (const id in sessions) delete sessions[id]
  sessions['b-again'] = 's1'
  now(tab('a-again'), tab('b-again'), tab('c'))
  assert.equal(out(), 'a-again,b-again')
})

test('a file without a tab is kept out by its path alone', () => {
  k.letAgentsIn({ id: '', path: '/a.docx' }, false, tabs, () => 's1')
  assert.deepEqual([k.filesKeptOut(), k.tabsKeptOut(), k.isSessionKeptOut('s1')], [['/a.docx'], [], false])
  // One that was stored before does nothing.
  assert.deepEqual(atStart, ['a'])
})

test('what a host says is still known beside what this person chose', () => {
  now(tab('a'))
  keepOut('a')
  k.letAgentsIn(tabs[0], false, tabs, sessionOf, 'host')
  assert.ok(k.isKeptOutByHost('a'))
  k.letAgentsIn(tabs[0], true, tabs, sessionOf, 'host')
  assert.ok(!k.isKeptOutByHost('a') && k.isKeptOut(tabs[0]))
})

test('let in again after its sharing broke off, it stays so once that goes on', () => {
  now(tab('a', '/a.docx'))
  sessions.a = 's1'
  keepOut('a')
  delete sessions.a
  letIn('a')
  assert.ok(!k.isSessionKeptOut('s1') && !k.isFileKeptOut('/a.docx'))
})

test('a host who lets agents in again leaves what this person chose', () => {
  now(tab('a'), tab('b'))
  sessions.a = 's1'
  keepOut('a')
  for (const on of [false, true]) for (const t of tabs) k.letAgentsIn(t, on, tabs, sessionOf, 'host')
  assert.equal(out(), 'a')
  k.letAgentsIn(tabs[1], false, tabs, sessionOf, 'host')
  assert.equal(out(), 'a,b')
})
