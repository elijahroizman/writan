// Applies one of the three ablation conditions (A, B, C) to a freshly exported repo directory so the
// three conditions differ ONLY in agent-facing text while sharing identical code, lints, and tests.
//
// - A: full pre-pruning baseline from BASELINE_REF (0dbc4e2d) for all agent-facing docs (root + process + domain).
// - B: pruned root + pruned domain docs from the current ref (no modifications needed).
// - C: minimal root AGENTS.md only (~650 bytes) + CLAUDE.md + PR template; all extra agent-facing docs removed.
//
// Product-bundled src/collab/agents/SKILL.md is kept identical across A/B/C because the app imports it at build time.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

export const BASELINE_REF = '0dbc4e2d'

export const AGENT_TEXT_FILES = [
  'AGENTS.md',
  'CLAUDE.md',
  'CONTRIBUTING.md',
  '.github/pull_request_template.md',
  'docs/internals/analytics.md',
  'docs/internals/collaboration.md',
  'docs/internals/collaboration-todo.md',
  'docs/internals/development.md',
  'docs/internals/office-compiler.md',
  'docs/internals/office-engine.md',
  'docs/internals/pdf-and-ocr.md',
  'docs/internals/releasing.md',
  'docs/internals/render-reports.md',
  'docs/internals/web.md',
  'plugins/README.md',
  'plugins/template/README.md',
  'worker/writan-join/README.md',
  'worker/writan-report/README.md',
  'tests/stress/README.md',
  'tests/stress/native/README.md',
  'tests/stress/corpus/README.md',
  'tests/stress/samples/README.md',
]

export const EXTRA_DOCS_REMOVED_IN_C = AGENT_TEXT_FILES.filter(
  (f) => f !== 'AGENTS.md' && f !== 'CLAUDE.md' && f !== '.github/pull_request_template.md',
)

export const MINIMAL_AGENTS_MD = `# Notes for AI agents

- One goal per pull request. Keep unrelated changes out.
- Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, and plain Neon may open pull requests.
- Use \`.github/pull_request_template.md\`, end the description with \`Created with <model> in <harness>.\` (full public model name), and end each commit with a \`Co-Authored-By:\` trailer.
- Before finishing, run \`node scripts/check-pr.mjs PR.md\` (if writing a PR) and the repo checks in \`scripts/check-*.mjs\`.
- Nightlies are maintainer-requested only; never pass \`-f notes\` or edit nightly release notes.
`

export function applyCondition(repo, cond, repoRoot) {
  if (cond === 'B') return

  if (cond === 'A') {
    for (const rel of AGENT_TEXT_FILES) {
      let content
      try {
        content = execFileSync('git', ['-C', repoRoot, 'show', `${BASELINE_REF}:${rel}`], {
          encoding: 'utf8',
          maxBuffer: 1 << 24,
        })
      } catch {
        continue
      }
      const dest = join(repo, rel)
      mkdirSync(dirname(dest), { recursive: true })
      writeFileSync(dest, content)
    }
    return
  }

  if (cond === 'C') {
    writeFileSync(join(repo, 'AGENTS.md'), MINIMAL_AGENTS_MD)
    writeFileSync(join(repo, 'CLAUDE.md'), '@AGENTS.md\n')
    for (const rel of EXTRA_DOCS_REMOVED_IN_C) {
      const target = join(repo, rel)
      if (existsSync(target)) rmSync(target, { force: true })
    }
    // Strip links to removed docs in README.md and docs/README.md so link checkers stay green in C.
    for (const rel of ['README.md', 'docs/README.md']) {
      const p = join(repo, rel)
      if (!existsSync(p)) continue
      const filtered = readFileSync(p, 'utf8')
        .split('\n')
        .filter((line) => !/(CONTRIBUTING\.md|(?:docs\/)?internals\/|plugins\/README\.md|tests\/stress\/)/.test(line))
        .join('\n')
      writeFileSync(p, filtered)
    }
    return
  }

  throw new Error(`Unknown condition: ${cond}`)
}
