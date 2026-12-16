import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../..', import.meta.url))

function parseTsCatalog() {
  const text = readFileSync(join(root, 'src/lib/ocr/catalog.ts'), 'utf8')
  const commitMatch = text.match(/export\s+const\s+TESSDATA_COMMIT\s*=\s*'([0-9a-f]{40})'/)
  assert.ok(commitMatch, 'Could not find TESSDATA_COMMIT in src/lib/ocr/catalog.ts')

  const arrayMatch = text.match(/export\s+const\s+OCR_PACK_CATALOG\s*=\s*\[([\s\S]*?)\]\s*as\s+const/)
  assert.ok(arrayMatch, 'Could not find OCR_PACK_CATALOG array in src/lib/ocr/catalog.ts')

  const packs = new Map()
  const re = /\{\s*code:\s*'([^']+)'[^}]*?\bsize:\s*(\d+)\s*,\s*sha256:\s*'([0-9a-f]{64})'\s*\}/g
  for (const m of arrayMatch[1].matchAll(re)) {
    const [, code, size, sha256] = m
    assert.ok(!packs.has(code), `Duplicate pack code ${code} in src/lib/ocr/catalog.ts`)
    packs.set(code, { size: Number.parseInt(size, 10), sha256 })
  }
  assert.ok(packs.size > 0, 'Could not parse OCR_PACK_CATALOG in src/lib/ocr/catalog.ts')
  return { commit: commitMatch[1], packs }
}

function parseRustCatalog() {
  const text = readFileSync(join(root, 'desktop/services/src/ocr.rs'), 'utf8')
  const urlMatch = text.match(
    /const\s+BASE_URL:\s*&str\s*=\s*"https:\/\/raw\.githubusercontent\.com\/tesseract-ocr\/tessdata_fast\/([0-9a-f]{40})\/"/,
  )
  assert.ok(urlMatch, 'Could not find BASE_URL commit in desktop/services/src/ocr.rs')

  const arrayMatch = text.match(/const\s+PACKS:\s*&\[Pack\]\s*=\s*&\[([\s\S]*?)\];/)
  assert.ok(arrayMatch, 'Could not find PACKS slice in desktop/services/src/ocr.rs')

  const packs = new Map()
  const re =
    /Pack\s*\{\s*code:\s*"([^"]+)"\s*,\s*size:\s*(\d+)\s*,\s*sha256:\s*"([0-9a-f]{64})"\s*,?\s*\}/gs
  for (const m of arrayMatch[1].matchAll(re)) {
    const [, code, size, sha256] = m
    assert.ok(!packs.has(code), `Duplicate pack code ${code} in desktop/services/src/ocr.rs`)
    packs.set(code, { size: Number.parseInt(size, 10), sha256 })
  }
  assert.ok(packs.size > 0, 'Could not parse PACKS in desktop/services/src/ocr.rs')
  return { commit: urlMatch[1], packs }
}

function parseCiPacks() {
  const text = readFileSync(join(root, '.github/workflows/ci.yml'), 'utf8')
  const baseMatch = text.match(
    /BASE="https:\/\/raw\.githubusercontent\.com\/tesseract-ocr\/tessdata_fast\/([0-9a-f]{40})"/,
  )
  assert.ok(baseMatch, 'Could not find tessdata_fast BASE commit in .github/workflows/ci.yml')

  const keyMatch = text.match(/key:\s*tessdata-fast-([0-9a-f]{40})-/)
  assert.ok(keyMatch, 'Could not find tessdata-fast cache key commit in .github/workflows/ci.yml')

  const packs = new Map()
  for (const m of text.matchAll(/^\s*verify_pack\s+([a-z_]+)\s+([0-9a-f]{64})\s*$/gm)) {
    packs.set(m[1], m[2])
  }
  assert.ok(packs.size > 0, 'Could not parse verify_pack calls in .github/workflows/ci.yml')
  return { baseCommit: baseMatch[1], keyCommit: keyMatch[1], packs }
}

test('OCR language pack catalog matches across TypeScript, Rust, and CI', () => {
  const ts = parseTsCatalog()
  const rust = parseRustCatalog()
  const ci = parseCiPacks()

  assert.equal(rust.commit, ts.commit, 'desktop/services/src/ocr.rs BASE_URL commit differs from TESSDATA_COMMIT')
  assert.equal(ci.baseCommit, ts.commit, '.github/workflows/ci.yml BASE commit differs from TESSDATA_COMMIT')
  assert.equal(ci.keyCommit, ts.commit, '.github/workflows/ci.yml cache key commit differs from TESSDATA_COMMIT')

  assert.deepEqual(
    [...rust.packs.keys()].sort(),
    [...ts.packs.keys()].sort(),
    'Pack code list differs between src/lib/ocr/catalog.ts and desktop/services/src/ocr.rs',
  )

  for (const [code, tsMeta] of ts.packs) {
    const rustMeta = rust.packs.get(code)
    assert.deepEqual(
      rustMeta,
      tsMeta,
      `Pack "${code}" size/sha256 differs between src/lib/ocr/catalog.ts and desktop/services/src/ocr.rs`,
    )
  }

  for (const [code, sha256] of ci.packs) {
    const tsMeta = ts.packs.get(code)
    assert.ok(tsMeta, `CI verify_pack "${code}" is missing from src/lib/ocr/catalog.ts`)
    assert.equal(
      sha256,
      tsMeta.sha256,
      `CI verify_pack "${code}" sha256 differs from src/lib/ocr/catalog.ts`,
    )
  }
})
