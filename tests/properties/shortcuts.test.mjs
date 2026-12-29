// Keyboard shortcuts (src/state/shortcuts.ts) on each platform, matched by TanStack Hotkeys:
//
//   node --test tests/properties/shortcuts.test.mjs
//
// Writan reads the platform once, when it starts, so each platform runs in its own process.

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { array, constant, elements, map, oneOf, property, tuple } from './prop.mjs'

const PLATFORMS = { mac: 'MacIntel', windows: 'Win32', linux: 'Linux x86_64' }
const platform = process.env.WRITAN_KEYS_PLATFORM

if (!platform) {
  for (const name of Object.keys(PLATFORMS)) {
    test(`shortcuts on ${name}`, () => {
      // Without the runner's NODE_TEST_CONTEXT, the child runs its own tests and reports them here.
      const { NODE_TEST_CONTEXT: _, ...env } = process.env
      const run = spawnSync(process.execPath, ['--test-reporter=dot', fileURLToPath(import.meta.url)], { env: { ...env, WRITAN_KEYS_PLATFORM: name }, encoding: 'utf8' })
      assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`)
      assert.match(run.stdout, /\.{8}/, 'every test ran')
    })
  }
} else {
  await platformTests(platform)
}

async function platformTests(platform) {
  const mac = platform === 'mac'
  const windows = platform === 'windows'
  Object.defineProperty(globalThis, 'navigator', { value: { platform: PLATFORMS[platform], userAgent: PLATFORMS[platform] }, configurable: true })
  const stored = new Map()
  globalThis.localStorage = {
    getItem: (k) => (stored.has(k) ? stored.get(k) : null),
    setItem: (k, v) => void stored.set(k, String(v)),
    removeItem: (k) => void stored.delete(k),
    clear: () => stored.clear(),
  }
  const src = new URL('../../src/', import.meta.url)
  let fresh = 0
  /** shortcuts.ts loaded anew, so it reads what's saved now. */
  const load = () => import(new URL(`state/shortcuts.ts#${++fresh}`, src).href)
  const shortcuts = await load()
  const { SHORTCUTS, useShortcuts, keysFor, scopesOverlap, isValidKeys, clashes, playsWhileTyping, shortcutFor, movedBuiltIn, pressedShortcut, shortcutLabel, withKeys, toAccelerator, fromMacKeys } = shortcuts
  const { keyLabel } = await import(new URL('lib/keys.ts', src).href)

  /** A key press as a browser reports it. `mod` is ⌘ on a Mac and Ctrl elsewhere. */
  function press(key, code, { mod = false, ctrl = false, alt = false, shift = false, meta = false, altGraph = false, composing = false, keyCode } = {}) {
    return {
      type: 'keydown',
      key,
      code,
      ctrlKey: ctrl || (mod && !mac),
      metaKey: meta || (mod && mac),
      altKey: alt,
      shiftKey: shift,
      repeat: false,
      isComposing: composing,
      keyCode: keyCode ?? (composing ? 229 : /^Key[A-Z]$/.test(code) ? code.charCodeAt(3) : 0),
      location: 0,
      getModifierState: (m) => m === 'AltGraph' && altGraph,
    }
  }
  const runs = (e, scope = 'docx') => shortcutFor(e, scope)?.id

  // ── Labels

  // ── Matching key presses

  test('shortcuts run from their keys, and Mod is ⌘ on a Mac and Ctrl elsewhere', () => {
    useShortcuts.getState().resetAll()
    assert.equal(runs(press('k', 'KeyK', { mod: true })), 'command-palette')
    assert.equal(runs(press('K', 'KeyK', { mod: true, shift: true })), 'docx.link')
    assert.equal(runs(press('s', 'KeyS', { mod: true })), 'save')
    assert.equal(runs(press('b', 'KeyB', { mod: true })), 'text.bold')
    assert.equal(runs(press('b', 'KeyB', { mod: true }), null), undefined, 'bold is only for documents and presentations')
    assert.equal(runs(press('=', 'Equal', { mod: true })), 'zoom-in')
    assert.equal(runs(press('+', 'NumpadAdd', { mod: true })), 'zoom-in', 'the numpad + zooms in')
    assert.equal(runs(press('-', 'NumpadSubtract', { mod: true })), 'zoom-out')
    // The other platform's modifier is no shortcut.
    assert.equal(runs(press('k', 'KeyK', mac ? { ctrl: true } : { meta: true })), undefined)
    // ⌥ on a Mac types a character; the key's place still names it.
    if (mac) assert.equal(runs(press('†', 'KeyT', { mod: true, alt: true, keyCode: 84 })), 'typewriter')
    if (mac) assert.equal(runs(press('≠', 'Equal', { alt: true })), 'docx.math')
    if (mac) assert.equal(runs(press('{', 'BracketLeft', { mod: true, shift: true })), 'prev-tab')
    if (mac) assert.equal(runs(press('[', 'BracketLeft', { mod: true, shift: true })), 'prev-tab', 'macOS can report the unshifted key with ⌘')
    if (!mac) assert.equal(runs(press('Tab', 'Tab', { mod: true, shift: true })), 'prev-tab')
  })

  test('⌘ shortcuts work on a Cyrillic or Greek layout, by the key’s place', () => {
    useShortcuts.getState().resetAll()
    assert.equal(runs(press('л', 'KeyK', { mod: true })), 'command-palette')
    assert.equal(runs(press('Л', 'KeyK', { mod: true, shift: true })), 'docx.link')
    assert.equal(runs(press('ы', 'KeyS', { mod: true })), 'save')
    assert.equal(runs(press('и', 'KeyB', { mod: true })), 'text.bold')
    assert.equal(runs(press('ς', 'KeyW', { mod: true })), 'close-tab')
    assert.equal(runs(press('т', 'KeyN', { mod: true, shift: true }), null), undefined)
    // Typing Cyrillic without ⌘ is typing.
    assert.equal(runs(press('л', 'KeyK')), undefined)
  })

  test('AltGr on Windows types characters, never shortcuts; Ctrl+Alt with a plain key is still Ctrl+Alt', () => {
    useShortcuts.getState().resetAll()
    if (!windows) return
    const altGr = (key, code) => press(key, code, { ctrl: true, alt: true, altGraph: true })
    // German AltGr+Q types @, Polish AltGr+A types ą (Ctrl+Alt+A is Change theme), German AltGr+2 types ².
    assert.equal(runs(altGr('@', 'KeyQ')), undefined)
    assert.equal(runs(altGr('ą', 'KeyA')), undefined)
    assert.equal(runs(altGr('²', 'Digit2'), null), undefined)
    assert.equal(runs(altGr('{', 'Digit7'), null), undefined)
    assert.equal(movedBuiltIn(altGr('ą', 'KeyA'), 'docx'), undefined)
    // Ctrl+Alt+M (Windows reports AltGraph for it too) adds a comment, and Ctrl+Alt+A changes the theme.
    assert.equal(runs(altGr('m', 'KeyM')), 'docx.comment')
    assert.equal(runs(altGr('m', 'KeyM'), 'pdf'), 'pdf.comment')
    assert.equal(runs(altGr('a', 'KeyA')), 'change-theme')
  })

  test('keys an input method is composing never run a shortcut', () => {
    useShortcuts.getState().resetAll()
    assert.equal(runs(press('k', 'KeyK', { mod: true, composing: true })), undefined)
    assert.equal(runs(press('Process', 'KeyK', { mod: true, keyCode: 229 })), undefined)
    assert.equal(pressedShortcut(press('1', 'Digit1', { mod: true, composing: true }), 'tab-number'), false)
    assert.equal(movedBuiltIn(press('k', 'KeyK', { mod: true, composing: true }), 'docx'), undefined)
  })

  // ── Changing keys

  test('a recorded press takes its keys from a shortcut written another way', () => {
    useShortcuts.getState().resetAll()
    // Hotkeys' recorder writes ⇧⌘[ as Mod+{, and Writan's default is the key's place.
    const e = mac ? press('{', 'BracketLeft', { mod: true, shift: true }) : press('|', 'Backslash', { mod: true, shift: true })
    const taken = mac ? 'prev-tab' : 'split-view'
    const keys = mac ? 'Mod+{' : 'Mod+|'
    assert.deepEqual(clashes('new-tab', keys), [], 'without the press, the two are different keys')
    assert.deepEqual(clashes('new-tab', keys, undefined, e).map((s) => s.id), [taken])
    assert.deepEqual(useShortcuts.getState().assign('new-tab', keys, e).map((s) => s.id), [taken])
    assert.equal(keysFor(taken), '')
    assert.equal(runs(e), 'new-tab')
    useShortcuts.getState().resetAll()
  })

  const editable = SHORTCUTS.filter((s) => !s.fixed)
  const fixed = SHORTCUTS.filter((s) => s.fixed)
  const BY_FIXED = new Set(fixed.map((s) => s.id))
  const someKeys = elements([...new Set([...SHORTCUTS.map((s) => s.keys), 'Mod+1', 'Mod+5', 'Mod+9', 'Mod+Alt+1', 'Mod+Shift+1', 'Mod+0', 'Control+Mod+Q', 'Mod+J', 'F5', 'Mod+{', 'K', ''])])

  /** Shortcuts whose keys someone changed must not take keys a fixed shortcut answers. */
  function assertFixedSafe(custom) {
    for (const f of fixed) assert.equal(keysFor(f.id, custom), f.keys, `${f.id} was changed`)
    for (const s of editable) {
      const keys = keysFor(s.id, custom)
      if (!keys || keys === s.keys) continue
      assert.ok(!clashes(s.id, keys, custom).some((f) => f.fixed), `${s.id} took ${keys} from a fixed shortcut`)
    }
  }

  const op = oneOf(
    map(tuple(elements(SHORTCUTS.map((s) => s.id)), someKeys), ([id, keys]) => ({ t: 'assign', id, keys })),
    map(elements(SHORTCUTS.map((s) => s.id)), (id) => ({ t: 'reset', id })),
    constant({ t: 'resetAll' }),
  )

  property('fixed shortcuts can never be taken or changed', array(op, 30), (ops) => {
    useShortcuts.getState().resetAll()
    for (const o of ops) {
      const before = useShortcuts.getState().custom
      if (o.t === 'assign') {
        const losers = useShortcuts.getState().assign(o.id, o.keys)
        assert.ok(losers.every((l) => !l.fixed))
        if (BY_FIXED.has(o.id)) assert.equal(useShortcuts.getState().custom, before)
      } else if (o.t === 'reset') useShortcuts.getState().reset(o.id)
      else useShortcuts.getState().resetAll()
      const custom = useShortcuts.getState().custom
      assertFixedSafe(custom)
      for (const id of Object.keys(custom)) assert.ok(!BY_FIXED.has(id), `${id} is fixed`)
      for (const [id, keys] of Object.entries(custom)) assert.ok(keys === '' || isValidKeys(keys), `${id}=${keys}`)
      assert.deepEqual(JSON.parse(stored.get('workspace.hotkeys') ?? '{}'), custom)
    }
  })

  test('settings saved by anyone load without touching fixed shortcuts', async () => {
    for (const raw of ['{"undo":"Mod+U","copy":"","tab-number":"Mod+T"}', '{"new-tab":"Mod+3","save":"Mod+C","open":"Mod+Alt+O"}', '{"new":"K","save":"Mod+Hyper+S","print":7}', '[1,2]', 'not json', '{"__proto__":{"x":1},"new":"Mod+Z"}']) {
      stored.clear()
      stored.set('workspace.hotkeys', raw)
      const custom = (await load()).useShortcuts.getState().custom
      for (const f of fixed) assert.ok(!(f.id in custom), `${f.id} loaded from ${raw}`)
      for (const [id, keys] of Object.entries(custom)) {
        const def = SHORTCUTS.find((s) => s.id === id)
        assert.ok(def && !def.fixed && (keys === '' || isValidKeys(keys)), `${id}=${keys} loaded from ${raw}`)
        assert.ok(!(keys && fixed.some((f) => scopesOverlap(f.scope, def.scope) && clashes(id, keys).includes(f))), `${id}=${keys} loaded`)
      }
    }
    stored.clear()
  })

  // ── Writan 1.1's saved keys

  test('keys saved by Writan 1.1 move over once, as Hotkeys strings', async () => {
    stored.clear()
    stored.set(
      'workspace.shortcuts',
      JSON.stringify({
        new: '⇧⌘N',
        'prev-tab': '⇧⌘[',
        settings: '⌥⌘,',
        'pptx.present': '⌘↩',
        'zoom-out': '⌘-',
        'toggle-left': '⌃⌘\\',
        print: 'F5',
        'docx.comment': '⌥⌘←',
        'reopen-tab': '',
        undo: '⌘U',
        open: '⌘C',
        quit: '⇧⌘Q',
        'not-a-shortcut': '⌘Y',
        save: 7,
      }),
    )
    const custom = (await load()).useShortcuts.getState().custom
    const expected = {
      new: 'Mod+Shift+N',
      'prev-tab': 'Mod+Shift+[BracketLeft]',
      settings: 'Mod+Alt+,',
      'pptx.present': 'Mod+Enter',
      'zoom-out': 'Mod+-',
      // ⌃ is Control on a Mac; Writan 1.1 never saved it elsewhere, where Mod is Control already.
      'toggle-left': mac ? 'Control+Meta+\\' : 'Mod+\\',
      print: 'F5',
      'docx.comment': 'Mod+Alt+ArrowLeft',
      'reopen-tab': '',
      ...(mac ? { quit: 'Mod+Shift+Q' } : {}),
    }
    assert.deepEqual(custom, expected)
    assert.deepEqual(JSON.parse(stored.get('workspace.hotkeys')), expected)
    // Once: the next start reads the new key, and the old one stays for an older Writan.
    assert.ok(stored.has('workspace.shortcuts'))
    stored.set('workspace.shortcuts', JSON.stringify({ new: '⌘J' }))
    assert.deepEqual((await load()).useShortcuts.getState().custom, expected)
    stored.clear()
  })

}
