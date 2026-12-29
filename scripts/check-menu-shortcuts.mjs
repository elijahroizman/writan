#!/usr/bin/env node
// On a Mac, the native menu bar (src-tauri/src/menu.rs) runs app-wide shortcuts: the page leaves
// those keys to the menu, except the ids in NOT_IN_MENU (src/state/shortcuts.ts), which it runs
// itself. A shortcut in neither silently does nothing there, so every remappable app-scope shortcut
// needs a menu Item with the same id or a place in NOT_IN_MENU, and not both. When the
// shortcut has default keys, the item needs the same keys (Mod → CmdOrCtrl, Control → Ctrl, and a
// key's place such as [Backslash] → \).
// Only the macOS menu counts: an item that only Windows builds is no help on a Mac.
//
// Usage: node scripts/check-menu-shortcuts.mjs [repo]
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const unescape = (s) => s.replace(/\\u([0-9a-fA-F]{4})/g, (_, h) => String.fromCharCode(parseInt(h, 16))).replace(/\\\\/g, '\\')

const WITHOUT_CUSTOM_ITEM = new Set(['tab-number', 'fullscreen-mac', 'undo', 'redo', 'cut', 'copy', 'paste', 'select-all'])

/** App-scope shortcuts that need a menu item: [{ id, keys (literal or null when computed), line }]. */
export function shortcutsNeedingMenu(source) {
  const out = []
  source.split('\n').forEach((line, i) => {
    const id = /\{\s*id:\s*'([^']+)'/.exec(line)?.[1]
    if (!id || !/scope:\s*'app'/.test(line)) return
    if (WITHOUT_CUSTOM_ITEM.has(id)) return
    // The system or the editor owns fixed keys; F11 and the like are Windows-only and the menu there only labels keys.
    if (/fixed:\s*true/.test(line) || /platform:\s*'windows'/.test(line)) return
    const expr = /keys:\s*(.+?)\s*(?:,\s*(?:through|alternates|builtIn|engineKeys|fixed|platform)\b|\s*\})/.exec(line)?.[1]
    if (!expr) return
    const literal = /^'((?:[^'\\]|\\.)*)'$/.exec(expr)
    out.push({ id, keys: literal ? unescape(literal[1]) : null, line: i + 1 })
  })
  return out
}

/** Menu items, from `Item("id", label, keys)` entries and `item(app, keys, "id", label, keys)` calls:
 *  Map id → list of accelerators, each a string, null when computed, or undefined for None. */
export function menuItems(source) {
  const items = new Map()
  const str = String.raw`"(?:[^"\\]|\\.)*"`
  const accel = String.raw`(None|Some\(\s*(${str}|[\w.]+)\s*\))`
  const forms = [
    new RegExp(String.raw`\bItem\(\s*"([^"]+)"\s*,\s*(?:${str}|[\w.]+)\s*,\s*${accel}\s*,?\s*\)`, 'g'),
    new RegExp(String.raw`\bitem\(\s*[\w.&]+\s*,\s*[\w.&]+\s*,\s*"([^"]+)"\s*,\s*(?:${str}|[\w.]+)\s*,\s*${accel}\s*,?\s*\)`, 'g'),
  ]
  for (const re of forms) {
    for (const m of source.matchAll(re)) {
      const value = m[2] === 'None' ? undefined : m[3].startsWith('"') ? unescape(m[3].slice(1, -1)) : null
      items.set(m[1], [...(items.get(m[1]) ?? []), value])
    }
  }
  return items
}

/** Index just past the string or `//` comment at `i`, or `i` when none starts there. */
function skipLiteral(s, i) {
  if (s[i] === '"') {
    let j = i + 1
    while (j < s.length && s[j] !== '"') j += s[j] === '\\' ? 2 : 1
    return j + 1
  }
  if (s.startsWith('//', i)) {
    const j = s.indexOf('\n', i)
    return j < 0 ? s.length : j
  }
  return i
}

/** Index just past the bracket that closes the one at `i`. */
function closing(s, i) {
  let depth = 0
  for (let j = i; j < s.length; ) {
    const k = skipLiteral(s, j)
    if (k !== j) {
      j = k
      continue
    }
    if ('([{'.includes(s[j])) depth++
    else if (')]}'.includes(s[j]) && --depth === 0) return j + 1
    j++
  }
  return s.length
}

/** Index just past the statement or block that starts at `i`: `let x = …;`, `{ … }` or `if … { … } else { … }`. */
function statementEnd(s, i) {
  for (let j = i; j < s.length; ) {
    const k = skipLiteral(s, j)
    if (k !== j) {
      j = k
      continue
    }
    if (s[j] === ';') return j + 1
    if (')]}'.includes(s[j])) return j
    if (!'([{'.includes(s[j])) {
      j++
      continue
    }
    j = closing(s, j)
    if (s[j - 1] !== '}') continue
    const next = /^\s*(;|else\b|[.?])?/.exec(s.slice(j))
    if (!next[1]) return j
    if (next[1] === ';') return j + next[0].length
  }
  return s.length
}

const NOT_MAC_ATTR = /#\[cfg\((?:not\(target_os\s*=\s*"macos"\)|windows|target_os\s*=\s*"(?:windows|linux)")\)\]/
const NOT_MAC_IF = /\bif\s+cfg!\((?:not\(target_os\s*=\s*"macos"\)|windows|target_os\s*=\s*"(?:windows|linux)")\)\s*\{/
const MAC_IF = /\bif\s+cfg!\(target_os\s*=\s*"macos"\)\s*\{/

/** menu.rs as a macOS build compiles it: code under a cfg that leaves macOS out is cut, and so is
 *  the else of `if cfg!(target_os = "macos")`. */
export function macOnly(source) {
  let s = source
  for (let m; (m = NOT_MAC_ATTR.exec(s)); ) s = s.slice(0, m.index) + s.slice(statementEnd(s, m.index + m[0].length))
  for (let m; (m = NOT_MAC_IF.exec(s)); ) {
    const open = m.index + m[0].length - 1
    s = s.slice(0, m.index) + 'if false {}' + s.slice(closing(s, open))
  }
  for (let from = 0, m; (m = MAC_IF.exec(s.slice(from))); ) {
    let end = closing(s, from + m.index + m[0].length - 1)
    const kept = end
    for (let e; (e = /^\s*else\b[^{]*\{/.exec(s.slice(end))); ) end = closing(s, end + e[0].length - 1)
    s = s.slice(0, kept) + s.slice(end)
    from = kept
  }
  return s
}

// Hotkeys' modifier names and Tauri's, lower-cased, as one name each.
const MODS = { mod: 'cmdorctrl', cmdorctrl: 'cmdorctrl', commandorcontrol: 'cmdorctrl', cmd: 'cmdorctrl', command: 'cmdorctrl', meta: 'cmdorctrl', control: 'ctrl', ctrl: 'ctrl', alt: 'alt', option: 'alt', shift: 'shift' }
// Hotkeys' key names, and keys written by their place, as Tauri names them (lower-cased).
const KEYS = { return: 'enter', esc: 'escape', arrowleft: 'left', arrowright: 'right', arrowup: 'up', arrowdown: 'down', '[backslash]': '\\', '[bracketleft]': '[', '[bracketright]': ']', '[comma]': ',', '[period]': '.', '[slash]': '/', '[semicolon]': ';', '[quote]': "'", '[backquote]': '`', '[equal]': '=', '[minus]': '-' }
/** A comparable form: sorted modifiers, then the key. "Mod+Alt+Shift+C" and "CmdOrCtrl+Alt+Shift+C" match. */
export function normalize(keys) {
  const parts = keys.endsWith('++') ? [...keys.slice(0, -2).split('+'), '+'] : keys.split('+')
  const key = parts.pop().toLowerCase()
  const named = KEYS[key] ?? key.replace(/^\[(?:key|digit)(\w)\]$/, '$1')
  return [...parts.map((p) => MODS[p.toLowerCase()] ?? p.toLowerCase()).sort(), named].join('+')
}

/** The ids in NOT_IN_MENU, which the page runs on a Mac too. */
export function notInMenu(source) {
  const list = /\bNOT_IN_MENU = new Set\(\[([^\]]*)\]/.exec(source)?.[1] ?? ''
  return new Set([...list.matchAll(/'([^']+)'/g)].map((m) => m[1]))
}

export function check(repo) {
  const source = readFileSync(join(repo, 'src/state/shortcuts.ts'), 'utf8')
  const shortcuts = shortcutsNeedingMenu(source)
  const left = notInMenu(source)
  const menu = menuItems(macOnly(readFileSync(join(repo, 'src-tauri/src/menu.rs'), 'utf8')))
  const problems = []
  for (const s of shortcuts) {
    const where = `src/state/shortcuts.ts:${s.line}`
    const accels = menu.get(s.id)
    if (left.has(s.id)) {
      if (accels) problems.push(`${where}: "${s.id}" is in NOT_IN_MENU but has a menu item in src-tauri/src/menu.rs. Take it out of one of them.`)
      continue
    }
    if (!accels) {
      const problem =
        s.keys === ''
          ? `${where}: "${s.id}" can be given keys in Settings but has no menu item with that id in src-tauri/src/menu.rs, so they do nothing on a Mac. Add one, or add the id to NOT_IN_MENU.`
          : `${where}: "${s.id}" has keys but no menu item with that id in src-tauri/src/menu.rs, so the shortcut does nothing on a Mac. Add one, or add the id to NOT_IN_MENU.`
      problems.push(problem)
    } else if (s.keys === '') {
      if (!accels.some((a) => a === undefined || a === null)) {
        problems.push(`${where}: "${s.id}" has no default keys here but ${accels.filter(Boolean).join(' or ')} in src-tauri/src/menu.rs. Make the accelerator None.`)
      }
    } else if (accels.every((a) => a === undefined)) {
      problems.push(`${where}: "${s.id}" has keys but its menu item has no accelerator (None). Give it Some("…") in src-tauri/src/menu.rs.`)
    } else if (s.keys !== null && !accels.some((a) => a === null || (typeof a === 'string' && normalize(a) === normalize(s.keys)))) {
      problems.push(`${where}: "${s.id}" is ${s.keys} here but ${accels.filter(Boolean).join(' or ')} in src-tauri/src/menu.rs. Make them the same keys.`)
    }
  }
  return problems
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const problems = check(process.argv[2] ?? process.cwd())
  for (const p of problems) console.log(process.env.GITHUB_ACTIONS ? `::error::${p}` : p)
  if (problems.length) process.exit(1)
  console.log('OK: every app shortcut has a matching native menu item or is in NOT_IN_MENU')
}
