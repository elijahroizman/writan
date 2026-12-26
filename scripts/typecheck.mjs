// Runs TypeScript checks for the app, or the projects named, in parallel using tsc-rs.
// Launches tsc-rs's JS entry point via process.execPath (no shell) so checkout paths containing
// spaces work reliably on Windows as well as macOS and Linux.
import { spawn } from 'node:child_process'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const entry = join(root, 'node_modules', 'tsc-rs', 'bin', 'tsc-rs.js')
const projects = process.argv.slice(2)
const targets = projects.length ? projects : ['.']

function check(project) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [entry, '--noEmit', '-p', project], {
      cwd: root,
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    const out = []
    child.stdout.on('data', (chunk) => out.push(chunk))
    child.stderr.on('data', (chunk) => out.push(chunk))
    child.on('error', reject)
    child.on('close', (code, signal) => resolve({ project, code, signal, output: Buffer.concat(out) }))
  })
}

const results = await Promise.all(targets.map(check))
let failed = false
for (const { code, signal, output } of results) {
  if (output.length) process.stderr.write(output)
  if (code !== 0 || signal) failed = true
}
if (failed) process.exitCode = 1
