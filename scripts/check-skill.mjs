#!/usr/bin/env node
// The skill shipped to outside agents (src/collab/agents/SKILL.md) and the MCP server's instructions
// (INSTRUCTIONS in src-tauri/src/collab/mcp.rs) name tools and parameters. This fails when one of those
// names isn't in the MCP tool definitions in src/collab/agents/*.ts, or is a tool Writan renamed (RENAMED in
// tools.ts), so neither text can drift from the tools.
//
// In SKILL.md it checks every backticked name, like `list_documents` or `at_end: true`. In INSTRUCTIONS,
// which has no backticks, it checks every snake_case word.

import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseAst } from 'rolldown/parseAst' // Vite's own bundler ships this TS parser.

/** Backticked words in SKILL.md that aren't tools or parameters. */
const NOT_TOOLS = new Set(['writan'])

const keyOf = (p) => (p.key?.type === 'Identifier' ? p.key.name : p.key?.type === 'Literal' ? String(p.key.value) : undefined)

function walk(node, visit) {
  if (!node || typeof node.type !== 'string') return
  visit(node)
  for (const v of Object.values(node)) {
    if (Array.isArray(v)) for (const c of v) walk(c, visit)
    else if (v && typeof v === 'object' && typeof v.type === 'string') walk(v, visit)
  }
}

/** Tool names, parameter names and RENAMED's keys from the tool sources, given as { file: code }. */
export function toolsOf(sources) {
  const asts = Object.entries(sources).map(([file, code]) => parseAst(code, { lang: 'ts' }, file))
  // Object constants any file spreads into a schema's properties, like TEXT_FORMAT or box.
  const consts = new Map()
  for (const ast of asts) walk(ast, (n) => {
    if (n.type === 'VariableDeclarator' && n.id.type === 'Identifier' && n.init?.type === 'ObjectExpression') consts.set(n.id.name, n.init)
  })
  const tools = new Set()
  const params = new Set()
  const renamed = new Set()
  const keysOf = (obj, seen = new Set()) => {
    for (const p of obj.properties) {
      if (p.type === 'SpreadElement') {
        const name = p.argument.type === 'Identifier' ? p.argument.name : undefined
        const from = name && consts.get(name)
        if (!from || seen.has(name)) throw new Error(`can't follow ...${name ?? '?'} in a tool's properties`)
        keysOf(from, new Set([...seen, name]))
      } else if (keyOf(p)) params.add(keyOf(p))
    }
  }
  for (const ast of asts) walk(ast, (n) => {
    if (n.type === 'VariableDeclarator' && n.id.name === 'RENAMED' && n.init?.type === 'ObjectExpression') for (const p of n.init.properties) renamed.add(keyOf(p))
    if (n.type !== 'ObjectExpression') return
    const props = new Map(n.properties.filter((p) => p.type === 'Property').map((p) => [keyOf(p), p.value]))
    const name = props.get('name')
    if (props.has('inputSchema') && name?.type === 'Literal') tools.add(name.value)
    const schema = props.get('properties')
    if (props.get('type')?.value === 'object' && schema?.type === 'ObjectExpression') keysOf(schema)
  })
  return { tools, params, renamed }
}

/** The names a skill mentions in backticks: the word, or the key before a colon, like at_end in `at_end: true`. */
export function skillNames(md) {
  const names = []
  for (const [, span] of md.replace(/^---\n[\s\S]*?\n---\n/, '').matchAll(/`([^`\n]+)`/g)) {
    const m = /^([a-z][a-z0-9_]*)(?::.*)?$/.exec(span)
    if (m && !NOT_TOOLS.has(m[1])) names.push(m[1])
  }
  return names
}

/** The snake_case words in mcp.rs's INSTRUCTIONS. */
export function instructionNames(rust) {
  const m = /const INSTRUCTIONS: &str = "([\s\S]*?)";/.exec(rust)
  if (!m) throw new Error('INSTRUCTIONS not found in mcp.rs')
  return [...m[1].matchAll(/\b[a-z]+(?:_[a-z]+)+\b/g)].map((x) => x[0])
}

/** Problems with the names in `skill` and `instructions`, one line each. */
export function checkNames({ tools, params, renamed }, skill, instructions) {
  const out = []
  const check = (where, name) => {
    if (renamed.has(name)) out.push(`${where}: \`${name}\` was renamed; see RENAMED in src/collab/agents/tools.ts`)
    else if (!tools.has(name) && !params.has(name)) out.push(`${where}: \`${name}\` is neither a tool nor a parameter`)
  }
  for (const n of new Set(skill)) check('SKILL.md', n)
  for (const n of new Set(instructions)) {
    if (renamed.has(n) || !tools.has(n)) out.push(`mcp.rs INSTRUCTIONS: ${n} is not a tool`)
  }
  return out
}

export function checkRepo(root) {
  const dir = join(root, 'src/collab/agents')
  const sources = Object.fromEntries(readdirSync(dir).filter((f) => f.endsWith('.ts')).map((f) => [f, readFileSync(join(dir, f), 'utf8')]))
  return checkNames(
    toolsOf(sources),
    skillNames(readFileSync(join(dir, 'SKILL.md'), 'utf8')),
    instructionNames(readFileSync(join(root, 'src-tauri/src/collab/mcp.rs'), 'utf8')),
  )
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkRepo(fileURLToPath(new URL('..', import.meta.url)))
  for (const p of problems) console.error(p)
  process.exit(problems.length ? 1 : 0)
}
