import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkRepo, checkSource } from '../../scripts/check-screenshot-scale.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))
const SHOT = `\nawait page.screenshot({ path: 'a.png' })`

test('the repo takes every screenshot at a set scale', () => {
  assert.deepEqual(checkRepo(root), [])
})

const ok = {
  'newContext with a scale': `const c = await browser.newContext({ viewport, deviceScaleFactor: 2 })`,
  'browser.newPage with a scale': `const page = await browser.newPage({ deviceScaleFactor: SCALE })`,
  'launchPersistentContext with a scale': `const c = await chromium.launchPersistentContext(dir, { deviceScaleFactor: 2 })`,
  "a context's newPage": `const page = await context.newPage()`,
  "harness launch()": `const { page } = await launch({ viewport: { width: 1400, height: 1100 } })`,
}
for (const [name, code] of Object.entries(ok)) {
  test(`allows ${name}`, () => assert.deepEqual(checkSource(code + SHOT, 'x.mjs'), []))
}

test('ignores files that take no screenshots', () => {
  assert.deepEqual(checkSource(`const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })`, 'x.mjs'), [])
})

const bad = {
  'newContext without a scale': [`const c = await browser.newContext({ timezoneId: 'UTC' })`, 'newContext()'],
  'newContext with no options': [`const c = await browser.newContext()`, 'newContext()'],
  'browser.newPage without a scale': [`const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })`, 'newPage()'],
  'session.browser.newPage': [`const page = await session.browser.newPage()`, 'newPage()'],
  'newContext at an explicit 1x': [`const c = await browser.newContext({ deviceScaleFactor: 1 })`, 'newContext()'],
  'launchPersistentContext without a scale': [`const c = await chromium.launchPersistentContext(dir, {})`, 'launchPersistentContext()'],
}
for (const [name, [code, call]] of Object.entries(bad)) {
  test(`flags ${name}`, () => {
    assert.deepEqual(checkSource(`// setup\n${code}${SHOT}`, 'tests/x.mjs'), [
      `tests/x.mjs:2: ${call} takes 1x screenshots. Pass deviceScaleFactor: 2, or use launch() from tests/stress/ui/harness.mjs.`,
    ])
  })
}

test('flags a file it cannot parse', () => {
  assert.deepEqual(checkSource(`const SHOTS = {\n  a: {},\n  },\n  b: {},\n}`, 'scripts/x.mjs'), [
    "scripts/x.mjs:4: doesn't parse, so its screenshots can't be checked. Fix the syntax error.",
  ])
})
