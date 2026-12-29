// Which engine tests a change needs, as the matrix of ci.yml's `engine-test`: the changed crates
// under crates/ and every crate built from them, in up to three jobs.
//
//   node scripts/engine-tests.mjs                 every crate's
//   git diff --name-only -z <base> HEAD | node scripts/engine-tests.mjs --changed
//
// A crate's tests read its own files, its dependencies' and some outside crates/ (OUTSIDE below).
// A change to one of those, or to anything in crates/ that isn't a crate's own, runs every test.
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('..', import.meta.url))

// Word's tests take longer than all the others together. Crates in neither list go in `others`.
const JOBS = [
  ['Word', ['office-word', 'office-word-wasm']],
  ['Excel and PowerPoint', ['office-sheets', 'office-sheets-wasm', 'office-slides', 'office-slides-wasm']],
]

/** Paths outside crates/ that run every engine test: ci.yml's `engine` filter, without its crates. */
export const OUTSIDE = [
  '.cargo/**',
  'src/engine/slides/**',
  'src/engine/fonts/**',
  'src/editors/pptx/Inspector.tsx',
  'tests/stress/samples/**',
  'tests/office-validator/**',
  'scripts/engine-samples.mjs',
  'scripts/engine-tests.mjs',
  '.github/workflows/ci.yml',
  '.github/actions/**',
]
const outside = (path) => OUTSIDE.some((p) => (p.endsWith('**') ? path.startsWith(p.slice(0, -2)) : path === p))

/** Each crate of the workspace, and the crates of it that it's built or tested with. */
function dependencies(crates) {
  const members = /^members = \[([^\]]*)\]/m.exec(readFileSync(join(crates, 'Cargo.toml'), 'utf8'))?.[1].match(/[\w-]+/g) ?? []
  const missed = readdirSync(crates).filter((d) => d.startsWith('office-') && existsSync(join(crates, d, 'Cargo.toml')) && !members.includes(d))
  if (!members.length || missed.length) throw new Error(`Can't read the workspace's members in crates/Cargo.toml (${missed.join(', ') || 'none found'})`)
  return new Map(members.map((name) => {
    // Any mention of another member counts, except in a comment, so a new way to write a
    // dependency isn't missed.
    const toml = readFileSync(join(crates, name, 'Cargo.toml'), 'utf8').replace(/^\s*#.*$/gm, '')
    return [name, members.filter((other) => other !== name && new RegExp(`(?<![\\w-])${other}(?![\\w-])`).test(toml))]
  }))
}

/** The crates whose tests these changed paths can affect, or null for all of them. */
export function affectedCrates(paths, root = ROOT) {
  const graph = dependencies(join(root, 'crates'))
  const affected = new Set()
  for (const path of paths) {
    if (!path.startsWith('crates/')) {
      if (outside(path)) return null
      continue
    }
    const name = /^crates\/([^/]+)\/./.exec(path)?.[1]
    // Its own workspace, which nothing here is built from.
    if (name === 'collab-wasm') continue
    if (!name || !graph.has(name)) return null
    affected.add(name)
  }
  for (let size = -1; size !== affected.size; ) {
    size = affected.size
    for (const [name, needs] of graph) if (needs.some((n) => affected.has(n))) affected.add(name)
  }
  return [...affected].sort()
}

/** The jobs of `engine-test`, each with the arguments that choose its packages for Cargo. */
export function engineTestJobs(affected) {
  const listed = JOBS.flatMap(([, crates]) => crates)
  if (!affected) {
    return [
      ...JOBS.map(([name, crates]) => ({ name, packages: crates.map((c) => `-p ${c}`).join(' ') })),
      { name: 'others', packages: ['--workspace', ...listed.map((c) => `--exclude ${c}`)].join(' ') },
    ]
  }
  return [...JOBS, ['others', affected.filter((c) => !listed.includes(c))]]
    .map(([name, crates]) => ({ name, packages: crates.filter((c) => affected.includes(c)).map((c) => `-p ${c}`).join(' ') }))
    .filter((job) => job.packages)
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const paths = process.argv.includes('--changed') ? readFileSync(0, 'utf8').split('\0').filter(Boolean) : null
  console.log(JSON.stringify(engineTestJobs(paths && affectedCrates(paths))))
}
