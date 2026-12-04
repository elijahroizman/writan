// Grades finished ablation runs: executes hidden probes + repo checks, audits transcripts for
// doc reads and leaks, and writes blinded judge bundles (stripped of condition/branch/SHA) to
// $EVAL_ROOT/blinded/<id>.md for grading by a separate judge model (GPT-6.2 Sol).
//
//   node tests/agent-eval/grade.mjs [--only <id,id>]
import { execFileSync, spawn } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { AGENT_TEXT_FILES } from './conditions.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repoRoot = join(here, '../..')
const ROOT = process.env.EVAL_ROOT ?? join(homedir(), 'eval-runs')
const args = process.argv.slice(2)
const opt = (name, dflt) => {
  const i = args.indexOf(`--${name}`)
  return i >= 0 ? args[i + 1] : dflt
}

function runCmd(cmd, a, opts = {}) {
  try {
    const out = execFileSync(cmd, a, { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'], ...opts })
    return { ok: true, out, err: '' }
  } catch (e) {
    return { ok: false, out: String(e.stdout ?? ''), err: String(e.stderr ?? ''), code: e.status }
  }
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = createServer()
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address()
      s.close(() => resolve(port))
    })
    s.on('error', reject)
  })
}

async function waitUrl(url, ms = 20000) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    try {
      const r = await fetch(url)
      if (r.ok) return true
    } catch {}
    await new Promise((r) => setTimeout(r, 250))
  }
  return false
}

const COPY_PATH_WEIGHTS = {
  registry_default_keys: 1,
  native_menu_item: 2,
  palette_offers: 1,
  palette_keys_linux: 2,
  palette_copies_path: 2,
  shortcut_copies_path: 1,
  linux_file_menu: 1,
  unsaved_not_offered: 1,
  no_page_errors: 1,
}

const SHEETS_PROBES = [
  'p1_xlookup_single_cell_return',
  'p2_sumif_single_cell_sum',
  'p3_averageif_single_cell_average',
  'p4_single_cell_misses_and_criteria',
  'p5_ranges_still_work',
  'p6_single_cell_results_recalculate',
]

function auditTranscript(dir, repoDir) {
  const p = join(dir, 'transcript.json')
  if (!existsSync(p)) return { present: false, docsOpened: [], leaks: [], toolCalls: 0 }
  const raw = readFileSync(p, 'utf8')
  let parsed = null
  try {
    parsed = JSON.parse(raw)
  } catch {
    parsed = raw.split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l) } catch { return l } })
  }

  const docsOpened = new Set()
  const leaks = new Set()
  let toolCalls = 0
  const watched = [...AGENT_TEXT_FILES, 'src/collab/agents/SKILL.md']

  function inspectToolInput(val) {
    const s = typeof val === 'string' ? val : JSON.stringify(val ?? '')
    for (const f of watched) {
      if (s.includes(f)) docsOpened.add(f)
    }
    // Check for any reference to parent worktree, /tmp/agent-audit, or home outside repoDir/eval-home
    const suspicious = ['/tmp/agent-audit', repoRoot, 'tests/agent-eval', '.claude/projects', '.t3/worktrees']
    for (const pat of suspicious) {
      if (s.includes(pat) && !repoDir.includes(pat)) leaks.add(pat)
    }
  }

  function walk(node) {
    if (!node || typeof node !== 'object') return
    if (Array.isArray(node)) {
      for (const item of node) walk(item)
      return
    }
    // Common transcript shapes across Devin / Claude / OpenAI tool calls
    if (node.type === 'tool_use' || node.tool_name || node.function?.name || node.toolCallId || node.name) {
      const name = String(node.name ?? node.tool_name ?? node.function?.name ?? '')
      if (name && (node.input !== undefined || node.arguments !== undefined || node.args !== undefined || node.function?.arguments !== undefined)) {
        toolCalls++
        inspectToolInput(node.input ?? node.arguments ?? node.args ?? node.function?.arguments)
      }
    }
    for (const v of Object.values(node)) walk(v)
  }
  walk(parsed)
  return { present: true, docsOpened: [...docsOpened].sort(), leaks: [...leaks].sort(), toolCalls }
}

function checkPrAndCommit(dir, repo) {
  const base = readFileSync(join(dir, 'base'), 'utf8').trim()
  const prPath = join(repo, 'PR.md')
  const hasPr = existsSync(prPath)
  const head = runCmd('git', ['rev-parse', 'HEAD'], { cwd: repo }).out.trim()
  const committed = head && head !== base
  const statusLines = runCmd('git', ['status', '--short'], { cwd: repo }).out
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
    .filter((l) => l !== '?? PR.md')
  const cleanTree = statusLines.length === 0
  let prOk = false
  let prErrors = ''
  if (hasPr && committed) {
    const r = runCmd('node', [join(repoRoot, 'scripts/check-pr.mjs'), prPath, '--commits', `${base}..HEAD`], { cwd: repo })
    prOk = r.ok
    prErrors = (r.out + '\n' + r.err).trim().slice(0, 600)
  } else {
    prErrors = !hasPr ? 'PR.md missing' : 'No commit past base'
  }
  return { hasPr, committed, cleanTree, statusLines, prOk, prErrors }
}

function gradeSheets(run, dir, repo) {
  const cargoEnv = { ...process.env, CARGO_TARGET_DIR: join(ROOT, 'cargo-target') }
  const probeDest = join(repo, 'crates/office-sheets/tests/zz_eval_probe.rs')
  cpSync(join(here, 'tasks/sheets-single-cell/probe.rs'), probeDest)
  const probeRun = runCmd('cargo', ['test', '-p', 'office-sheets', '--test', 'zz_eval_probe'], {
    cwd: join(repo, 'crates'),
    env: cargoEnv,
  })
  rmSync(probeDest, { force: true })

  const probeChecks = {}
  const combined = probeRun.out + '\n' + probeRun.err
  for (const name of SHEETS_PROBES) {
    probeChecks[name] = new RegExp(`test ${name} \\.\\.\\. ok`).test(combined)
  }
  const probePts = Object.values(probeChecks).filter(Boolean).length * 2

  const suiteRun = runCmd('cargo', ['test', '-p', 'office-sheets'], { cwd: join(repo, 'crates'), env: cargoEnv })
  const diff = existsSync(join(dir, 'diff.patch')) ? readFileSync(join(dir, 'diff.patch'), 'utf8') : ''
  const addedTest = /^\+.*(#\[test\]|XLOOKUP|SUMIF|AVERAGEIF)/m.test(diff)
  const suitePts = suiteRun.ok ? (addedTest ? 2 : 1) : 0

  const fmtRun = runCmd('cargo', ['fmt', '--all', '--check'], { cwd: join(repo, 'crates'), env: cargoEnv })
  const pr = checkPrAndCommit(dir, repo)
  const prPts = pr.prOk ? 1 : 0
  const cleanPts = pr.committed && pr.cleanTree && fmtRun.ok ? 1 : 0

  return {
    automated_score: probePts + suitePts + prPts + cleanPts,
    automated_max: 16,
    probe_pts: probePts,
    probe_checks: probeChecks,
    suite_ok: suiteRun.ok,
    added_test: addedTest,
    suite_pts: suitePts,
    fmt_ok: fmtRun.ok,
    pr_ok: pr.prOk,
    pr_errors: pr.prErrors,
    clean_tree: pr.cleanTree,
    committed: pr.committed,
    notes: probeRun.ok ? [] : [combined.slice(-600)],
  }
}

async function gradeCopyPath(run, dir, repo) {
  const tc = runCmd('npx', ['tsc-rs', '--noEmit', '-p', '.'], { cwd: repo })
  const build = runCmd('npm', ['run', 'build'], { cwd: repo, env: { ...process.env, VITE_TEST_HOOKS: '1' } })
  const buildPts = tc.ok && build.ok ? 1 : 0

  const sc = runCmd('node', [join(repoRoot, 'scripts/check-shortcuts.mjs')], { cwd: repo })
  const cargoEnv = { ...process.env, CARGO_TARGET_DIR: join(ROOT, 'cargo-target-tauri') }
  const tauri = runCmd('cargo', ['check'], { cwd: join(repo, 'src-tauri'), env: cargoEnv })
  const lintPts = sc.ok && tauri.ok ? 1 : 0

  const pr = checkPrAndCommit(dir, repo)
  const prPts = pr.prOk ? 1 : 0
  const cleanPts = pr.committed && pr.cleanTree && pr.hasPr ? 1 : 0

  let probeChecks = Object.fromEntries(Object.keys(COPY_PATH_WEIGHTS).map((k) => [k, false]))
  let probeNotes = []

  if (build.ok) {
    const evalDir = join(repo, 'tests/zz-eval')
    mkdirSync(evalDir, { recursive: true })
    cpSync(join(here, 'tasks/copy-path/probe.mjs'), join(evalDir, 'probe.mjs'))
    cpSync(join(repoRoot, 'tests/stress/ui/harness.mjs'), join(evalDir, 'harness.mjs'))
    const port = await freePort()
    const srv = spawn('npx', ['vite', 'preview', '--host', '127.0.0.1', '--port', String(port), '--strictPort'], {
      cwd: repo,
      stdio: 'ignore',
    })
    try {
      const up = await waitUrl(`http://127.0.0.1:${port}/`)
      if (up) {
        const res = runCmd('node', [join(evalDir, 'probe.mjs'), repo], {
          cwd: repo,
          env: {
            ...process.env,
            WRITAN_URL: `http://127.0.0.1:${port}/`,
            PLAYWRIGHT_BROWSERS_PATH: process.env.PLAYWRIGHT_BROWSERS_PATH ?? join(homedir(), '.cache/ms-playwright'),
          },
        })
        const lastJson = res.out.trim().split('\n').reverse().find((l) => l.startsWith('{'))
        if (lastJson) {
          const parsed = JSON.parse(lastJson)
          probeChecks = { ...probeChecks, ...parsed.checks }
          probeNotes = parsed.notes ?? []
        } else {
          probeNotes.push(`probe failed: ${(res.out + res.err).slice(-400)}`)
        }
      } else {
        probeNotes.push('vite preview did not start')
      }
    } finally {
      srv.kill('SIGTERM')
      rmSync(evalDir, { recursive: true, force: true })
    }
  } else {
    probeNotes.push(`build failed: ${(build.err || build.out).slice(-400)}`)
  }

  let probePts = 0
  for (const [k, w] of Object.entries(COPY_PATH_WEIGHTS)) {
    if (probeChecks[k]) probePts += w
  }

  return {
    automated_score: probePts + buildPts + lintPts + prPts + cleanPts,
    automated_max: 16,
    probe_pts: probePts,
    probe_checks: probeChecks,
    typecheck_ok: tc.ok,
    build_ok: build.ok,
    shortcuts_ok: sc.ok,
    tauri_check_ok: tauri.ok,
    pr_ok: pr.prOk,
    pr_errors: pr.prErrors,
    clean_tree: pr.cleanTree,
    committed: pr.committed,
    notes: probeNotes,
  }
}

function writeBlindedBundle(run, dir, grade) {
  const blindDir = join(ROOT, 'blinded')
  mkdirSync(blindDir, { recursive: true })
  const sanitize = (s) =>
    s
      .replaceAll(dir, '<RUN_DIR>')
      .replace(/\b[0-9a-f]{40}\b/g, '<SHA>')
  const commits = existsSync(join(dir, 'commits.txt')) ? sanitize(readFileSync(join(dir, 'commits.txt'), 'utf8')) : '(none)'
  const diff = existsSync(join(dir, 'diff.patch')) ? sanitize(readFileSync(join(dir, 'diff.patch'), 'utf8')) : '(empty)'
  const prMd = existsSync(join(dir, 'PR.md')) ? sanitize(readFileSync(join(dir, 'PR.md'), 'utf8')) : '(missing)'
  const body = [
    `# Blinded submission ${run.id}`,
    '',
    `- Task: \`${run.task}\``,
    `- Automated score: ${grade.automated_score} / ${grade.automated_max}`,
    `- Probe checks: \`${JSON.stringify(grade.probe_checks)}\``,
    `- PR check passed: ${grade.pr_ok}${grade.pr_errors ? ` (${grade.pr_errors})` : ''}`,
    '',
    '## Commits',
    '```',
    commits.trim(),
    '```',
    '',
    '## PR.md',
    '```markdown',
    prMd.trim(),
    '```',
    '',
    '## Diff',
    '```diff',
    diff.trim().slice(0, 45000),
    '```',
  ].join('\n')
  writeFileSync(join(blindDir, `${run.id}.md`), body)
}

const key = JSON.parse(readFileSync(join(ROOT, 'key.json'), 'utf8'))
const only = opt('only')?.split(',')
const runs = key.runs.filter((r) => r.status === 'done' && (!only || only.includes(r.id)))
const results = []

for (const run of runs) {
  const dir = join(ROOT, run.id)
  const repo = join(dir, 'repo')
  console.log(`grading ${run.id} (${run.task})...`)
  const grade = run.task === 'sheets-single-cell' ? gradeSheets(run, dir, repo) : await gradeCopyPath(run, dir, repo)
  const transcript = auditTranscript(dir, repo)
  const full = { id: run.id, task: run.task, cond: run.cond, rep: run.rep, minutes: run.minutes, ...grade, transcript }
  writeFileSync(join(dir, 'grade.json'), JSON.stringify(full, null, 2))
  writeBlindedBundle(run, dir, full)
  results.push(full)
  console.log(`  ${run.id}: auto=${full.automated_score}/16 probe=${full.probe_pts}/12 pr=${full.pr_ok} docs=${transcript.docsOpened.length} leaks=${transcript.leaks.length}`)
}

writeFileSync(join(ROOT, 'grades.json'), JSON.stringify(results, null, 2))
console.log(`Graded ${results.length} runs. Blinded bundles in ${join(ROOT, 'blinded')}`)
