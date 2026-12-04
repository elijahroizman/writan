// Lists the repo's agent-facing text with byte sizes, at a git ref (default HEAD).
//   node tests/agent-eval/inventory.mjs [ref] [--json]
// Classes: root (loaded into every agent session), process (how to contribute), domain (architecture and
// subsystem docs), skill (shipped to outside agents by the app), human (user docs, runbooks, changelog).
import { execFileSync } from 'node:child_process'

const ref = process.argv.slice(2).find((a) => !a.startsWith('--')) ?? 'HEAD'
const git = (...args) => execFileSync('git', args, { encoding: 'utf8', maxBuffer: 1 << 26 })

export function classify(path) {
  if (/^(AGENTS|CLAUDE)\.md$/.test(path) || /^\.(cursor|windsurf|claude|agents)\//.test(path)) return 'root'
  if (path === 'CONTRIBUTING.md' || path === '.github/pull_request_template.md') return 'process'
  if (/(^|\/)SKILL\.md$/.test(path)) return 'skill'
  if (path.startsWith('docs/internals/') || /^(plugins|tests|worker|crates|scripts)\/.*README\.md$/.test(path)) return 'domain'
  if (path.startsWith('tests/agent-eval/')) return 'eval'
  if (path.startsWith('tests/stress/samples/')) return 'fixture'
  return 'human'
}

const files = git('ls-tree', '-r', '--long', ref)
  .trim()
  .split('\n')
  .map((line) => {
    const [meta, path] = line.split('\t')
    return { path, bytes: Number(meta.trim().split(/\s+/)[3]) }
  })
  .filter((f) => /\.(md|mdc)$/.test(f.path) || /^\.(cursor|windsurf|claude)\//.test(f.path))
  .map((f) => ({ ...f, class: classify(f.path) }))
  .filter((f) => f.class !== 'fixture' && f.class !== 'eval')
  .sort((a, b) => a.class.localeCompare(b.class) || b.bytes - a.bytes)

if (process.argv.includes('--json')) {
  console.log(JSON.stringify(files, null, 2))
} else {
  const totals = {}
  for (const f of files) totals[f.class] = (totals[f.class] ?? 0) + f.bytes
  console.log(`| file | class | bytes |\n|---|---|---:|`)
  for (const f of files) console.log(`| ${f.path} | ${f.class} | ${f.bytes} |`)
  console.log(`\n| class | bytes |\n|---|---:|`)
  for (const [c, b] of Object.entries(totals)) console.log(`| ${c} | ${b} |`)
  const agent = ['root', 'process', 'domain', 'skill'].reduce((s, c) => s + (totals[c] ?? 0), 0)
  console.log(`| agent-facing (root+process+domain+skill) | ${agent} |`)
}
