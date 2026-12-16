#!/usr/bin/env node
// The MCP server's instructions (INSTRUCTIONS in desktop/services/src/collab/mcp.rs) name tools. This fails when
// one of those names isn't a tool in the MCP tool definitions in src/collab/agents/*.ts, or is a tool Writan
// renamed (RENAMED in tools.ts), so the instructions can't drift from the tools. INSTRUCTIONS has no
// backticks, so it checks every snake_case word.

import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseAst } from 'rolldown/parseAst' // Vite's own bundler ships this TS parser.

const keyOf = (p) => (p.key?.type === 'Identifier' ? p.key.name : p.key?.type === 'Literal' ? String(p.key.value) : undefined)

function walk(node, visit) {
  if (!node || typeof node.type !== 'string') return
  visit(node)
  for (const v of Object.values(node)) {
    if (Array.isArray(v)) for (const c of v) walk(c, visit)
    else if (v && typeof v === 'object' && typeof v.type === 'string') walk(v, visit)
  }
}

/** Tool names and RENAMED's keys from the tool sources, given as { file: code }. */
export function toolsOf(sources) {
  const tools = new Set()
  const renamed = new Set()
  for (const [file, code] of Object.entries(sources)) walk(parseAst(code, { lang: 'ts' }, file), (n) => {
    if (n.type === 'VariableDeclarator' && n.id.name === 'RENAMED' && n.init?.type === 'ObjectExpression') for (const p of n.init.properties) renamed.add(keyOf(p))
    if (n.type !== 'ObjectExpression') return
    const props = new Map(n.properties.filter((p) => p.type === 'Property').map((p) => [keyOf(p), p.value]))
    const name = props.get('name')
    if (props.has('inputSchema') && name?.type === 'Literal') tools.add(name.value)
  })
  return { tools, renamed }
}

/** The snake_case words in mcp.rs's INSTRUCTIONS. */
export function instructionNames(rust) {
  const m = /const INSTRUCTIONS: &str = "([\s\S]*?)";/.exec(rust)
  if (!m) throw new Error('INSTRUCTIONS not found in mcp.rs')
  return [...m[1].matchAll(/\b[a-z]+(?:_[a-z]+)+\b/g)].map((x) => x[0])
}

/** Problems with the names in `instructions`, one line each. */
export function checkNames({ tools, renamed }, instructions) {
  const out = []
  for (const n of new Set(instructions)) {
    if (renamed.has(n)) out.push(`mcp.rs INSTRUCTIONS: ${n} was renamed; see RENAMED in src/collab/agents/tools.ts`)
    else if (!tools.has(n)) out.push(`mcp.rs INSTRUCTIONS: ${n} is not a tool`)
  }
  return out
}

export function checkRepo(root) {
  const dir = join(root, 'src/collab/agents')
  const sources = Object.fromEntries(readdirSync(dir).filter((f) => f.endsWith('.ts')).map((f) => [f, readFileSync(join(dir, f), 'utf8')]))
  return checkNames(toolsOf(sources), instructionNames(readFileSync(join(root, 'desktop/services/src/collab/mcp.rs'), 'utf8')))
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkRepo(fileURLToPath(new URL('..', import.meta.url)))
  for (const p of problems) console.error(p)
  process.exit(problems.length ? 1 : 0)
}
