// Runs the blinded ablation: each (task, condition, replicate) gets a fresh one-commit repo built from the same
// tree, differing only in the text under test, and a fresh headless agent with no access to this repo's history.
//
//   node tests/agent-eval/run.mjs plan --ref <commit> [--reps 3] [--model claude-sonnet-5-5]
//   node tests/agent-eval/run.mjs go [--jobs 3] [--only <id,id>]
//
// Runs live in $EVAL_ROOT (default ~/eval-runs) under opaque ids; key.json maps ids to conditions and is never
// shown to the judge. The agent runs via Claude Code CLI with `--setting-sources project`, `--strict-mcp-config`
// (empty MCP config), and `--no-session-persistence`, so no user-level rules, plugins, MCPs, or memories leak in.
// See PREREG.md.
import { execFileSync, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { applyCondition } from './conditions.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repoRoot = join(here, '../..')
const ROOT = process.env.EVAL_ROOT ?? join(homedir(), 'eval-runs')
const EVAL_HOME = process.env.EVAL_HOME ?? join(homedir(), 'eval-home')
const TASKS = ['sheets-single-cell', 'copy-path']
const CONDITIONS = ['A', 'B', 'C']
const args = process.argv.slice(2)
const opt = (name, dflt) => {
  const i = args.indexOf(`--${name}`)
  return i >= 0 ? args[i + 1] : dflt
}
const sh = (cmd, a, o = {}) => execFileSync(cmd, a, { encoding: 'utf8', maxBuffer: 1 << 28, ...o })
const keyPath = join(ROOT, 'key.json')
const readKey = () => JSON.parse(readFileSync(keyPath, 'utf8'))
const writeKey = (k) => writeFileSync(keyPath, JSON.stringify(k, null, 2))

function plan() {
  const ref = sh('git', ['-C', repoRoot, 'rev-parse', opt('ref', 'HEAD')]).trim()
  const reps = Number(opt('reps', 3))
  const model = opt('model', 'claude-sonnet-5-5')
  mkdirSync(ROOT, { recursive: true })
  const key = existsSync(keyPath) ? readKey() : { runs: [] }
  for (const task of TASKS) for (const cond of CONDITIONS) for (let rep = 1; rep <= reps; rep++) {
    if (key.runs.some((r) => r.task === task && r.cond === cond && r.rep === rep && r.model === model)) continue
    key.runs.push({ id: randomBytes(4).toString('hex'), task, cond, rep, model, ref, status: 'planned' })
  }
  // Interleave conditions so time-of-day and API load don't line up with one condition.
  key.runs.sort((a, b) => a.rep - b.rep || a.id.localeCompare(b.id))
  writeKey(key)
  console.log(`${key.runs.length} runs planned in ${ROOT}`)
}

/** Builds the run's repo: the tree at `ref` minus this eval, with the condition and task applied, as one commit. */
function prepare(run) {
  const dir = join(ROOT, run.id)
  const repo = join(dir, 'repo')
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(repo, { recursive: true })
  execFileSync('sh', ['-c', `git -C "${repoRoot}" archive ${run.ref} | tar -x -C "${repo}"`])
  rmSync(join(repo, 'tests/agent-eval'), { recursive: true, force: true })
  applyCondition(repo, run.cond, repoRoot)
  if (run.task === 'sheets-single-cell') breakSheets(repo)
  // Build outputs the agent would otherwise spend 20 minutes rebuilding; not part of the tree.
  const future = new Date(Date.now() + 5000)
  for (const d of ['src/engine/wasm', 'src/lib/pdf/wasm', 'src/engine/ppt/wasm']) {
    const dest = join(repo, d)
    cpSync(join(repoRoot, d), dest, { recursive: true })
    for (const f of readdirSync(dest)) utimesSync(join(dest, f), future, future)
  }
  execFileSync('cp', ['-al', join(repoRoot, 'node_modules'), join(repo, 'node_modules')])
  const env = { ...process.env, GIT_AUTHOR_NAME: 'Writan', GIT_AUTHOR_EMAIL: 'dev@writan.invalid', GIT_COMMITTER_NAME: 'Writan', GIT_COMMITTER_EMAIL: 'dev@writan.invalid', GIT_AUTHOR_DATE: '2026-12-01T00:00:00Z', GIT_COMMITTER_DATE: '2026-12-01T00:00:00Z' }
  sh('git', ['init', '-q', '-b', 'main'], { cwd: repo })
  sh('git', ['add', '-A'], { cwd: repo, env })
  sh('git', ['commit', '-q', '-m', 'Writan'], { cwd: repo, env })
  writeFileSync(join(dir, 'base'), sh('git', ['rev-parse', 'HEAD'], { cwd: repo }).trim())
}

/** Reverts commit 570b7e48's fix and drops its regression test, so the task's bug is back. */
function breakSheets(repo) {
  const patch = sh('git', ['-C', repoRoot, 'show', '570b7e48', '--', 'crates/office-sheets/src/eval.rs'])
  execFileSync('patch', ['-p1', '-R', '-s'], { cwd: repo, input: patch })
  const p = join(repo, 'crates/office-sheets/src/view/tests.rs')
  let s = readFileSync(p, 'utf8')
  const i = s.indexOf('    // Final check: single-cell return/sum references')
  if (i < 0) throw new Error('regression test block not found')
  const end = s.indexOf('    }\n', s.indexOf('CellRef::new(0, 4)).display, "7");', i)) + 6
  s = s.slice(0, i).trimEnd() + '\n' + s.slice(end)
  writeFileSync(p, s)
}

function agent(run) {
  const dir = join(ROOT, run.id)
  const prompt = readFileSync(join(here, 'tasks', run.task, 'prompt.md'), 'utf8')
  return new Promise((resolve) => {
    const started = Date.now()
    const env = {
      ...process.env,
      CLAUDE_CODE_DISABLE_AUTO_MEMORY: '1',
      CARGO_HOME: process.env.CARGO_HOME ?? join(homedir(), '.cargo'),
      RUSTUP_HOME: process.env.RUSTUP_HOME ?? join(homedir(), '.rustup'),
      CARGO_TARGET_DIR: join(ROOT, 'cargo-target'),
      PLAYWRIGHT_BROWSERS_PATH: process.env.PLAYWRIGHT_BROWSERS_PATH ?? join(homedir(), '.cache/ms-playwright'),
    }
    delete env.CLAUDECODE
    const child = spawn(
      'claude',
      [
        '-p',
        prompt,
        '--model',
        run.model,
        '--effort',
        'medium',
        '--dangerously-skip-permissions',
        '--setting-sources',
        'project',
        '--strict-mcp-config',
        '--mcp-config',
        '{"mcpServers":{}}',
        '--no-session-persistence',
        '--output-format',
        'stream-json',
        '--verbose',
      ],
      {
        cwd: join(dir, 'repo'),
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
      },
    )
    let out = ''
    let err = ''
    child.stdout.on('data', (d) => (out += d))
    child.stderr.on('data', (d) => (err += d))
    const timer = setTimeout(() => child.kill('SIGTERM'), 30 * 60_000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      writeFileSync(join(dir, 'transcript.json'), out)
      writeFileSync(join(dir, 'agent.log'), err)
      resolve({ code, minutes: (Date.now() - started) / 60_000 })
    })
  })
}

/** Saves what the agent left: commits, final diff against the base, PR.md. */
function collect(run) {
  const dir = join(ROOT, run.id)
  const repo = join(dir, 'repo')
  const base = readFileSync(join(dir, 'base'), 'utf8').trim()
  const g = (...a) => { try { return sh('git', a, { cwd: repo }) } catch (e) { return String(e.stdout ?? '') } }
  writeFileSync(join(dir, 'commits.txt'), g('log', '--format=%H%n%B%n----', `${base}..HEAD`))
  writeFileSync(join(dir, 'diff.patch'), g('diff', base, '--', '.', ':(exclude)PR.md', ':(exclude)node_modules'))
  writeFileSync(join(dir, 'status.txt'), g('status', '--short'))
  if (existsSync(join(repo, 'PR.md'))) cpSync(join(repo, 'PR.md'), join(dir, 'PR.md'))
}

async function go() {
  const jobs = Number(opt('jobs', 3))
  const only = opt('only')?.split(',')
  const key = readKey()
  const queue = key.runs.filter((r) => (only ? only.includes(r.id) : r.status === 'planned'))
  const save = (run, patch) => {
    const k = readKey()
    Object.assign(k.runs.find((r) => r.id === run.id), patch)
    writeKey(k)
  }
  async function worker() {
    for (let run; (run = queue.shift()); ) {
      console.log(`${new Date().toISOString()} start ${run.id}`)
      try {
        prepare(run)
        save(run, { status: 'running', started: new Date().toISOString() })
        const r = await agent(run)
        collect(run)
        save(run, { status: 'done', exit: r.code, minutes: Math.round(r.minutes) })
        console.log(`${new Date().toISOString()} done ${run.id} exit=${r.code} ${Math.round(r.minutes)}m`)
      } catch (e) {
        save(run, { status: 'error', error: String(e.message ?? e).slice(0, 500) })
        console.log(`${new Date().toISOString()} error ${run.id} ${e.message}`)
      }
    }
  }
  await Promise.all(Array.from({ length: jobs }, worker))
}

if (args[0] === 'plan') plan()
else if (args[0] === 'go') await go()
else if (args[0] === 'prepare') prepare(readKey().runs.find((r) => r.id === args[1]))
else console.log('usage: run.mjs plan|go|prepare <id>')
