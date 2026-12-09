import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkNames, checkRepo, instructionNames, toolsOf } from '../../scripts/check-instructions.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('the MCP instructions name only tools that exist', () => {
  assert.deepEqual(checkRepo(root), [])
})

const sources = {
  'a.ts': `
    export const TOOLS = [
      { name: 'add_shape', description: '', inputSchema: { type: 'object', properties: { document: doc, fill } } },
      { name: 'leave_document', description: '', inputSchema: { type: 'object', properties: { document: doc } } },
    ]
    export const RENAMED = { move_shape: 'add_shape' }
  `,
}

test('finds tools and renamed tools', () => {
  const { tools, renamed } = toolsOf(sources)
  assert.deepEqual([...tools].sort(), ['add_shape', 'leave_document'])
  assert.deepEqual([...renamed], ['move_shape'])
})

test('reads snake_case words from INSTRUCTIONS', () => {
  const rust = 'const INSTRUCTIONS: &str = "Start with add_shape, then leave_document. Plain words don\'t count.";'
  assert.deepEqual(instructionNames(rust), ['add_shape', 'leave_document'])
})

test('reports unknown and renamed names', () => {
  const found = toolsOf(sources)
  assert.deepEqual(checkNames(found, ['leave_document']), [])
  assert.deepEqual(checkNames(found, ['move_shape', 'fill', 'set_theme']), [
    'mcp.rs INSTRUCTIONS: move_shape was renamed; see RENAMED in src/collab/agents/tools.ts',
    'mcp.rs INSTRUCTIONS: fill is not a tool',
    'mcp.rs INSTRUCTIONS: set_theme is not a tool',
  ])
})
