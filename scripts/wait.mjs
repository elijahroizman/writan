// Waits for a job that's running somewhere else, such as a build over SSH or a benchmark in a VM,
// and returns within about a second of it finishing, where a fixed `sleep 300` waits out the rest.
//
//   node scripts/wait.mjs [--timeout 9m] [--while '<command>'] -- '<command>'
//
//   node scripts/wait.mjs -- "ssh bbb 'grep EXIT build.log'"
//   node scripts/wait.mjs --while "ssh bbb 'pgrep -f bench.py'" -- "ssh bbb 'cat results.json'"
//   node scripts/wait.mjs -- "vm exec $id -- cmd /c type done.txt"
//
// Runs the command once a second until it succeeds, then prints what it printed. With --while, a
// job that has stopped without finishing fails the wait at once (exit 1) instead of at the time
// limit (exit 124). The limit is 9 minutes unless given, since agents' tools stop at 10.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const EVERY = 1000

/** Milliseconds in `90`, `90s`, `9m` or `1h`. */
export function duration(text) {
  const [, n, unit] = /^(\d+(?:\.\d+)?)(s|m|h)?$/.exec(text ?? '') ?? []
  if (!n) throw new Error(`Not a length of time: ${text}. Use 90s, 9m or 1h.`)
  return n * { s: 1000, m: 60_000, h: 3_600_000 }[unit ?? 's']
}

/** Runs a shell command, for at most `limit` ms: whether it succeeded, and what it printed. */
function attempt(command, limit) {
  return new Promise((resolve) => {
    // In its own process group, so stopping it also stops what it started, such as ssh.
    const child = spawn(command, { shell: true, stdio: ['ignore', 'pipe', 'pipe'], detached: process.platform !== 'win32' })
    const output = []
    child.stdout.on('data', (chunk) => output.push(chunk))
    child.stderr.on('data', (chunk) => output.push(chunk))
    const timer = setTimeout(() => {
      try {
        if (process.platform === 'win32') child.kill()
        else process.kill(-child.pid, 'SIGKILL')
      } catch {
        // It has just ended by itself.
      }
    }, limit)
    const end = (ok) => {
      clearTimeout(timer)
      resolve({ ok, output: Buffer.concat(output) })
    }
    child.once('error', () => end(false))
    child.once('close', (code) => end(code === 0))
  })
}

/** Waits until `command` succeeds: `done`, `stopped` if `running` fails first, or `timeout`. */
export async function waitFor(command, { timeout = duration('9m'), running = null, every = EVERY } = {}) {
  const end = performance.now() + timeout
  let last = Buffer.alloc(0)
  for (;;) {
    const started = performance.now()
    const left = () => Math.max(1, end - performance.now())
    // Asked first: a job that ends between the two has finished, and the command sees that.
    const alive = !running || (await attempt(running, left())).ok
    const { ok, output } = await attempt(command, left())
    if (output.length) last = output
    if (ok) return { how: 'done', output }
    if (performance.now() >= end) return { how: 'timeout', output: last }
    if (!alive) return { how: 'stopped', output: last }
    await new Promise((resolve) => setTimeout(resolve, Math.min(left(), Math.max(0, every - (performance.now() - started)))))
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  const dashes = args.indexOf('--')
  const options = dashes < 0 ? [] : args.slice(0, dashes)
  const command = dashes < 0 ? '' : args.slice(dashes + 1).join(' ')
  const given = {}
  for (let i = 0; i < options.length; i += 2) {
    if (!['--timeout', '--while'].includes(options[i]) || !options[i + 1]) throw new Error(`Unknown option ${options[i]}. See the top of scripts/wait.mjs.`)
    given[options[i].slice(2)] = options[i + 1]
  }
  if (!command) throw new Error("Usage: node scripts/wait.mjs [--timeout 9m] [--while '<command>'] -- '<command>'")
  const started = performance.now()
  const { how, output } = await waitFor(command, { ...(given.timeout ? { timeout: duration(given.timeout) } : {}), running: given.while ?? null })
  process.stdout.write(output)
  const took = `${((performance.now() - started) / 1000).toFixed(1)} s`
  console.error({ done: `Done after ${took}.`, stopped: `Stopped without finishing, after ${took}.`, timeout: `Not finished after ${took}.` }[how])
  process.exitCode = { done: 0, stopped: 1, timeout: 124 }[how]
}
