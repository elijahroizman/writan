// The memory of the processes that run the page, read from /proc, so Linux only.
import { readFileSync, readdirSync } from 'node:fs'

/** Every process under `pid`. */
export function descendants(pid) {
  const children = new Map()
  for (const entry of readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue
    try {
      const ppid = Number(readFileSync(`/proc/${entry}/stat`, 'utf8').split(') ')[1].split(' ')[1])
      if (!children.has(ppid)) children.set(ppid, [])
      children.get(ppid).push(Number(entry))
    } catch {}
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
