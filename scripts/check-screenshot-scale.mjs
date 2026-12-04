#!/usr/bin/env node
// Screenshots are taken at 2x: readers are on Retina Macs, and Playwright's default 1x looks faint and blurred
// there. In a tests/ or scripts/ .mjs file that calls .screenshot(, every browser.newContext(), browser.newPage()
// and launchPersistentContext() must pass deviceScaleFactor; launch() in tests/stress/ui/harness.mjs does (2 by
// default). Files that take no screenshots are exempt: their scale doesn't matter.

import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseAst } from 'rolldown/parseAst' // Vite's own bundler ships this parser.

const nameOf = (n) => n?.type === 'Identifier' ? n.name : n?.type === 'MemberExpression' ? nameOf(n.property) : undefined

function calls(node, out = []) {
  if (node.type === 'CallExpression') out.push(node)
  for (const key in node) {
    const value = node[key]
    if (Array.isArray(value)) for (const v of value) v && typeof v.type === 'string' && calls(v, out)
    else if (value && typeof value.type === 'string') calls(value, out)
  }
  return out
}

// Creates pages with their own scale: newContext() and launchPersistentContext() on anything, newPage() on a
// browser (a context's newPage() inherits the context's scale).
function createsPages(call) {
  if (call.callee.type !== 'MemberExpression') return false
  const method = nameOf(call.callee.property)
  if (method === 'newContext' || method === 'launchPersistentContext') return true
  return method === 'newPage' && /browser/i.test(nameOf(call.callee.object) ?? '')
}

// A literal scale must be 2; a computed one (an option, an env override) is trusted.
const hasScale = (call) =>
  call.arguments.some((a) => a.type === 'ObjectExpression' && a.properties.some((p) =>
    p.type === 'Property' && nameOf(p.key) === 'deviceScaleFactor' && !(p.value.type === 'Literal' && p.value.value !== 2)))

/** Problems in one file's source, as "file:line: message" strings. */
export function checkSource(code, file) {
  let all
  try {
    all = calls(parseAst(code, { lang: 'js' }, file))
  } catch (error) {
    return [`${file}:${error.loc?.line ?? 1}: doesn't parse, so its screenshots can't be checked. Fix the syntax error.`]
  }
  if (!all.some((c) => c.callee.type === 'MemberExpression' && nameOf(c.callee.property) === 'screenshot')) return []
  return all.filter((c) => createsPages(c) && !hasScale(c)).map((c) => {
    const line = code.slice(0, c.start).split('\n').length
    return `${file}:${line}: ${nameOf(c.callee.property)}() takes 1x screenshots. Pass deviceScaleFactor: 2, or use launch() from tests/stress/ui/harness.mjs.`
  })
}

function* scripts(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    // tests/agent-eval/ is the ablation harness, not a screenshot script.
    if (entry.name === 'node_modules' || entry.name === 'agent-eval') continue
    const path = join(dir, entry.name)
    if (entry.isDirectory()) yield* scripts(path)
    else if (entry.name.endsWith('.mjs')) yield path
  }
}

/** Problems in tests/ and scripts/ under `root`. */
export function checkRepo(root) {
  const problems = []
  for (const top of ['tests', 'scripts']) {
    for (const path of scripts(join(root, top))) problems.push(...checkSource(readFileSync(path, 'utf8'), relative(root, path)))
  }
  return problems
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkRepo(join(fileURLToPath(import.meta.url), '../..'))
  for (const p of problems) console.error(p)
  process.exit(problems.length ? 1 : 0)
}
