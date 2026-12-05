import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkNames, checkRepo, instructionNames, skillNames, toolsOf } from '../../scripts/check-skill.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('SKILL.md and the MCP instructions name only tools and parameters that exist', () => {
  assert.deepEqual(checkRepo(root), [])
})

const sources = {
  'a.ts': `
    const box = { x: { type: 'number' }, y: { type: 'number' } }
    export const TOOLS = [
      { name: 'add_shape', description: '', inputSchema: { type: 'object', properties: { document: doc, ...box, fill } } },
      { name: 'leave_document', description: '', inputSchema: { type: 'object', properties: { document: doc } } },
    ]
    export const RENAMED = { move_shape: 'add_shape' }
  `,
}

test('finds tools, parameters through spreads and shorthand, and renamed tools', () => {
  const { tools, params, renamed } = toolsOf(sources)
  assert.deepEqual([...tools].sort(), ['add_shape', 'leave_document'])
  assert.deepEqual([...params].sort(), ['document', 'fill', 'x', 'y'])
  assert.deepEqual([...renamed], ['move_shape'])
})

test('reads backticked names, keys before a colon, and skips the front matter', () => {
  const md = '---\nname: writan\ndescription: `nope`\n---\nCall `add_shape` with `fill: "none"` and `x`, not `"fill"` or `#k3f9x2`. The `writan` server.'
  assert.deepEqual(skillNames(md), ['add_shape', 'fill', 'x'])
})

test('reads snake_case words from INSTRUCTIONS', () => {
  const rust = 'const INSTRUCTIONS: &str = "Start with add_shape, then leave_document. Plain words don\'t count.";'
  assert.deepEqual(instructionNames(rust), ['add_shape', 'leave_document'])
})

test('reports unknown and renamed names', () => {
  const found = toolsOf(sources)
  assert.deepEqual(checkNames(found, ['add_shape', 'fill'], ['leave_document']), [])
  assert.deepEqual(checkNames(found, ['move_shape', 'stroke'], ['fill', 'set_theme']), [
    'SKILL.md: `move_shape` was renamed; see RENAMED in src/collab/agents/tools.ts',
    'SKILL.md: `stroke` is neither a tool nor a parameter',
    'mcp.rs INSTRUCTIONS: fill is not a tool',
    'mcp.rs INSTRUCTIONS: set_theme is not a tool',
  ])
})
