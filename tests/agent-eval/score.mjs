// Joins automated grades (<run>/grade.json) with the blind judge's scores ($EVAL_ROOT/judge.json, keyed by run id)
// and applies PREREG.md's prune rule. Prints a Markdown scorecard.
//   EVAL_ROOT=~/eval-runs-r4 node tests/agent-eval/score.mjs
import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

const ROOT = process.env.EVAL_ROOT ?? join(homedir(), 'eval-runs')
const key = JSON.parse(readFileSync(join(ROOT, 'key.json'), 'utf8'))
const judge = JSON.parse(readFileSync(join(ROOT, 'judge.json'), 'utf8')).scores

const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b)
  return s.length % 2 ? s[(s.length - 1) / 2] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2
}

const rows = key.runs.map((r) => {
  const g = JSON.parse(readFileSync(join(ROOT, r.id, 'grade.json'), 'utf8'))
  const j = judge[r.id]
  if (!j) throw new Error(`no judge score for ${r.id}`)
  // Automated is out of 16; the judge's two criteria are 0–2 each. Total out of 20.
  return { ...r, auto: g.automated_score, judge: j.fix + j.pr, total: g.automated_score + j.fix + j.pr, docs: g.transcript.docsOpened, failed: Object.entries(g.probe_checks).filter(([, v]) => !v).map(([k]) => k), pr_ok: g.pr_ok, why: j.why }
})

const tasks = [...new Set(rows.map((r) => r.task))]
const conds = ['A', 'B', 'C']
const med = {}
console.log('| task | condition | totals (of 20) | median | automated | judge |\n|---|---|---|---:|---|---|')
for (const t of tasks) for (const c of conds) {
  const rs = rows.filter((r) => r.task === t && r.cond === c).sort((a, b) => a.rep - b.rep)
  med[`${t}/${c}`] = median(rs.map((r) => r.total))
  console.log(`| ${t} | ${c} | ${rs.map((r) => r.total).join(', ')} | ${med[`${t}/${c}`]} | ${rs.map((r) => r.auto).join(', ')} | ${rs.map((r) => r.judge).join(', ')} |`)
}
const overall = Object.fromEntries(conds.map((c) => [c, median(rows.filter((r) => r.cond === c).map((r) => r.total))]))
console.log(`\nOverall medians (6 runs each): ${conds.map((c) => `${c} ${overall[c]}`).join(', ')}`)

// PREREG.md: keep the larger set only if its overall median beats the smaller set's by at least 2.
const keep = (big, small) => overall[big] >= overall[small] + 2
console.log(`\nPrune rule 1 (A vs B): ${keep('A', 'B') ? 'keep A' : 'drop A, keep the pruned docs (B)'} — median A ${overall.A} vs B ${overall.B}.`)
console.log(`Prune rule 2 (B vs C): ${keep('B', 'C') ? 'keep B' : 'drop the extra prose in B, shrink to C'} — median B ${overall.B} vs C ${overall.C}.`)
for (const t of tasks) {
  console.log(`Per-task medians, ${t}: ${conds.map((c) => `${c} ${med[`${t}/${c}`]}`).join(', ')}`)
}

console.log('\n| run | task | cond | auto | judge | probe misses | PR check | docs opened | judge says |\n|---|---|---|---:|---:|---|---|---|---|')
for (const r of rows.sort((a, b) => a.task.localeCompare(b.task) || a.cond.localeCompare(b.cond) || a.rep - b.rep)) {
  console.log(`| ${r.id} | ${r.task} | ${r.cond}${r.rep} | ${r.auto} | ${r.judge} | ${r.failed.join(', ') || '—'} | ${r.pr_ok ? 'pass' : 'fail'} | ${r.docs.join(', ') || '—'} | ${r.why} |`)
}
const opened = new Map()
for (const r of rows) for (const d of r.docs) opened.set(d, (opened.get(d) ?? 0) + 1)
console.log(`\nDocs opened by tool call, runs out of 18: ${[...opened].sort((a, b) => b[1] - a[1]).map(([d, n]) => `${d} ${n}`).join(', ')}`)
