#!/usr/bin/env node
// Shortcuts are TanStack Hotkeys strings ("Mod+Shift+S") shown through keyLabel() in src/lib/keys.ts,
// withKeys() or <Kbd>, so a Mac reads ⇧⌘S and Windows and Linux read Ctrl+Shift+S. This fails on Mac key
// text (⌘⌥⇧⌃) written into the source, which every platform would see, unless it's in an `isMac ?`
// branch or used as data (matched or compared, never shown).

import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseAst } from 'rolldown/parseAst' // Vite's own bundler ships this TS/JSX parser.

const MAC = /[⌘⌥⇧⌃]/
// Keys used as data (matching, parsing), never shown.
const DATA_METHODS = new Set(['includes', 'startsWith', 'endsWith', 'indexOf', 'split', 'test', 'match', 'exec'])

const nameOf = (n) => n?.type === 'Identifier' || n?.type === 'JSXIdentifier' ? n.name : n?.type === 'MemberExpression' ? nameOf(n.property) : n?.type === 'Literal' ? String(n.value) : undefined
const isMacTest = (n) => nameOf(n) === 'isMac' || (n?.type === 'LogicalExpression' && n.operator === '&&' && (isMacTest(n.left) || isMacTest(n.right)))

/** True when the text at the end of `path` never reaches the screen, or only on a Mac. */
function allowed(path) {
  for (let i = path.length - 2; i >= 0; i--) {
    const p = path[i], child = path[i + 1]
    switch (p.type) {
      case 'CallExpression':
        if (p.arguments.includes(child) && p.callee.type === 'MemberExpression' && DATA_METHODS.has(nameOf(p.callee))) return true
        break
      case 'ConditionalExpression':
        if (child === p.consequent && isMacTest(p.test)) return true // Mac-only text: shown raw on purpose
        break
      case 'BinaryExpression':
        if (['===', '!==', '==', '!='].includes(p.operator)) return true
        break
      default:
        if (p.type.startsWith('TS') && !/^TS(As|Satisfies|NonNull|TypeAssertion)Expression$/.test(p.type)) return true // a type, not a value
        if (p.type.startsWith('JSX') && p.type !== 'JSXExpressionContainer') return false // shown as JSX text
        if (/Statement$|Declaration$|Declarator$|Function/.test(p.type) || p.type === 'AssignmentExpression') return false
    }
  }
  return false
}

const lineAt = (code, offset) => code.slice(0, offset).split('\n').length
const show = (s) => JSON.stringify(s.trim().length > 60 ? s.trim().slice(0, 57) + '…' : s.trim())

/** Problems in one file's source, as "file:line: message" strings. */
export function checkSource(code, file) {
  let ast
  try {
    ast = parseAst(code, { lang: file.endsWith('.tsx') ? 'tsx' : 'ts' }, file)
  } catch (error) {
    return [`${file}:${error.loc?.line ?? 1}: doesn't parse, so its shortcuts can't be checked. Fix the syntax error.`]
  }
  const problems = []
  const visit = (node, path) => {
    path.push(node)
    let text
    if (node.type === 'Literal' && typeof node.value === 'string') text = node.value
    else if (node.type === 'JSXText') text = node.value
    else if (node.type === 'TemplateLiteral') text = node.quasis.map((q) => q.value.cooked ?? q.value.raw).join('…')
    if (text !== undefined && MAC.test(text) && !allowed(path)) {
      problems.push(`${file}:${lineAt(code, node.start)}: ${show(text)} shows a Mac key on Windows. Write the keys as a Hotkeys string ("Mod+S") and show them with keyLabel(), withKeys() or <Kbd>.`)
    }
    for (const key in node) {
      if (key === 'parent') continue
      const value = node[key]
      if (Array.isArray(value)) for (const v of value) v && typeof v.type === 'string' && visit(v, path)
      else if (value && typeof value.type === 'string') visit(value, path)
    }
    path.pop()
  }
  visit(ast, [])
  return problems
}

function* sources(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'node_modules' || entry.name === 'dist') continue
    const path = join(dir, entry.name)
    if (entry.isDirectory()) yield* sources(path)
    else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith('.d.ts')) yield path
  }
}

/** Problems in src/ and plugins/ under `root`. */
export function checkRepo(root) {
  const problems = []
  for (const top of ['src', 'plugins']) {
    for (const path of sources(join(root, top))) problems.push(...checkSource(readFileSync(path, 'utf8'), relative(root, path)))
  }
  return problems
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkRepo(join(fileURLToPath(import.meta.url), '../..'))
  for (const p of problems) console.error(p)
  process.exit(problems.length ? 1 : 0)
}
