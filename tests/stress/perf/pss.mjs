// The memory of the processes that run the page, read from /proc, so Linux only. descendants()
// and withEnv() also work on macOS.
import { spawnSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'

/** Every process as [pid, parent pid]. */
function processes() {
  if (process.platform !== 'linux') {
    const ps = spawnSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' })
    return (ps.stdout ?? '').trim().split('\n').map((line) => line.trim().split(/\s+/).map(Number))
  }
  const out = []
  for (const entry of readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue
    try {
      out.push([Number(entry), Number(readFileSync(`/proc/${entry}/stat`, 'utf8').split(') ')[1].split(' ')[1])])
    } catch {}
  }
  return out
}

/** Every process whose environment has `name=value`, which its children inherit. */
export function withEnv(name, value) {
  const entry = `${name}=${value}`
  if (process.platform !== 'linux') {
    // -E adds the environment after the command, for this user's processes. Zombies are already
    // stopped, and wait for their parent.
    const ps = spawnSync('ps', ['-A', '-E', '-ww', '-o', 'pid=,stat=,command='], { encoding: 'utf8' })
    return (ps.stdout ?? '')
      .split('\n')
      .map((line) => line.trim().split(/\s+/))
      .filter(([, stat = '', ...rest]) => !stat.startsWith('Z') && rest.includes(entry))
      .map(([pid]) => Number(pid))
  }
  const out = []
  for (const pid of readdirSync('/proc')) {
    if (!/^\d+$/.test(pid)) continue
    try {
      if (readFileSync(`/proc/${pid}/environ`, 'latin1').split('\0').includes(entry)) out.push(Number(pid))
    } catch {}
  }
  return out
}

/** Every process under `pid`. */
export function descendants(pid) {
  const children = new Map()
  for (const [child, ppid] of processes()) {
    if (!children.has(ppid)) children.set(ppid, [])
    children.get(ppid).push(child)
  }
  const out = []
  const walk = (p) => {
    for (const c of children.get(p) ?? []) {
      out.push(c)
      walk(c)
    }
  }
  walk(pid)
  return out
}

/** PSS in MB of the page processes under `pid`: Chromium's renderers, or WebKit's web process. */
export function pageMemoryMb(pid = process.pid) {
  let kb = 0
  for (const child of descendants(pid)) {
    let cmd = ''
    try {
      cmd = readFileSync(`/proc/${child}/cmdline`, 'utf8')
    } catch {
      continue
    }
    if (!/--type=renderer|WebProcess/.test(cmd)) continue
    try {
      kb += Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${child}/smaps_rollup`, 'utf8'))?.[1] ?? 0)
    } catch {}
  }
  return Math.round(kb / 1024)
}
