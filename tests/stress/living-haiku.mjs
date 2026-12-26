// Whether Haiku connects the right statements to the right cells, on made-up documents. It calls
// the real model through the Claude Code on this computer, signed in as you, so CI doesn't run it:
//
//   node tests/stress/living-haiku.mjs [effort] [case]
//
// Run it after changing src-tauri/src/living/prompt.md. It fails on a wrong or missed connection,
// a wording that doesn't give the sentence back, and "1 seats". Read the other wordings yourself.
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { phrase, validPhrasing } from '../../src/links/phrasing.ts'

const file = (name) => readFileSync(new URL(`../../src-tauri/src/living/${name}`, import.meta.url), 'utf8')
const [effort = 'low', only] = process.argv.slice(2)
// Each number is [row, column, value, shown?], each paragraph [text, { quoted part: number }].
const CASES = {
  workshop: {
    numbers: [['Capacity', '', 100], ['Booked', '', 96], ['Available', '', 4], ['Budget', '', 1000], ['Spent', '', 850], ['Remaining', '', 150], ['Days ahead', '', 3]],
    text: [['Workshop briefing'], ['Update: We have four seats left. See you there.', { 'four seats': 2 }], ["We're $150 under budget.", { '$150 under': 5 }], ['Bookings are at 96.', { 96: 1 }], ['We are three days ahead of schedule.', { 'three days ahead': 6 }], ['The main hall opens at 9 am, and lunch is in room 4.'], ['Please send any changes to all 3 organisers before Friday.']],
  },
  full: {
    numbers: [['Capacity', '', 100], ['Booked', '', 100], ['Available', '', 0], ['Remaining budget', '', -70, '-$70.00'], ['Replies', '', 0], ['Volunteers needed', '', 2], ['Cancelled', '', 0]],
    text: [["We're fully booked, so please stop taking names.", { 'fully booked': 2 }], ["We've gone over budget by $70.", { '$70': 3 }], ['Nobody has replied to the survey yet.', { Nobody: 4 }], ['We still need two more volunteers, and nobody has cancelled so far.', { 'two more volunteers': 5, nobody: 6 }]],
  },
  results: {
    numbers: [['Revenue', 'Q3', 1100000, '$1,100,000'], ['Revenue', 'Q4', 1250000, '$1,250,000'], ['Costs', 'Q3', 900000, '$900,000'], ['Costs', 'Q4', 980000, '$980,000'], ['Profit', 'Q4', 270000, '$270,000'], ['Revenue growth', 'Q4', 0.136, '13.6%'], ['Headcount', 'Q4', 42]],
    text: [['Fourth quarter results'], ['Revenue grew 13.6% to $1.25 million.', { '13.6%': 5, '$1.25 million': 1 }], ['Costs came to $980,000, leaving a profit of $270,000.', { '$980,000': 3, '$270,000': 4 }], ['Our 42 staff made that happen.', { '42 staff': 6 }], ['We expect 42% of customers to renew, as they did in 2019.']],
  },
  ops: {
    numbers: [['Laptops in stock', '', 3], ['Signatures still needed', '', 12], ['River level vs flood line (cm)', '', -3], ['Members', '', 23], ['Open incidents', '', 1], ['Uptime', '', 0.9987, '99.87%']],
    text: [['Only three laptops are left in stock.', { 'three laptops': 0 }], ['We need 12 more signatures to reach our goal.', { '12 more signatures': 1 }], ['The river is 3 cm below the flood line.', { '3 cm below': 2 }], ['Twenty-three members have joined.', { 'Twenty-three': 3 }], ['There is one open incident.', { 'one open incident': 4 }], ['Uptime was 99.87% this month.', { '99.87%': 5 }], ['See section 3 for the 12-step checklist.']],
  },
  targets: {
    numbers: [['Active users', '', 1204], ['Average response time (s)', '', 1.8], ['Tickets closed', 'North', 58], ['Tickets closed', 'South', 41]],
    text: [['Support update'], ['We passed our target of 1,000 active users and now have 1,204.', { '1,204': 0 }], ['Average response time is 1.8 seconds, inside our 2-second limit.', { '1.8 seconds': 1 }], ['The southern team closed 41 tickets and the northern team 58.', { '41 tickets': 3, 58: 2 }]],
  },
  unrelated: {
    numbers: [['Seats', '', 4], ['Year', '', 2026], ['Days ahead', '', 9]],
    text: [['Minutes of the meeting held on 9 May 2026'], ['Doors open at 9 am in room 4.'], ['She has worked here for four years.'], ['"We had four seats left", he recalled of the 1998 tour.']],
  },
}

function ask(input) {
  return new Promise((resolve, reject) => {
    const started = performance.now()
    const child = spawn('claude', ['-p', '--safe-mode', '--strict-mcp-config', '--no-session-persistence', '--model', 'haiku', '--effort', effort, '--output-format', 'json',
      '--system-prompt', file('prompt.md'), '--json-schema', JSON.stringify(JSON.parse(file('schema.json'))), '--tools', ''], { cwd: tmpdir() })
    let out = ''
    let err = ''
    child.stdout.on('data', (d) => (out += d))
    child.stderr.on('data', (d) => (err += d))
    child.on('close', () => {
      try {
        const reply = JSON.parse(out)
        if (reply.is_error || !reply.structured_output) throw Error(reply.result)
        resolve({ links: reply.structured_output.links, ms: performance.now() - started, cost: reply.total_cost_usd, model: Object.keys(reply.modelUsage ?? {}).join() })
      } catch (e) {
        reject(Error(`${e.message} ${err} ${out.slice(0, 300)}`))
      }
    })
    child.stdin.end(JSON.stringify(input))
  })
}

let failed = 0
let total = 0
const run = async ([name, { numbers, text }]) => {
  const { links, ms, cost, model } = await ask({
    numbers: numbers.map(([row, column, value, shown], id) => ({ id, where: `${name}.xlsx Sheet1`, row, ...(column && { column }), value, ...(shown && { shown }) })),
    text: text.map(([t], id) => [id, t]),
    check: text.map((_, id) => id),
  })
  const lines = [`\n${name}: ${(ms / 1000).toFixed(1)} s, $${cost?.toFixed(4)}, ${model}`]
  const bad = (why) => { failed++; lines.push('  FAIL ' + why) }
  const left = [...links]
  text.forEach(([t, wanted = {}], id) => {
    for (const [part, number] of Object.entries(wanted)) {
      total++
      const i = left.findIndex((l) => l.text === id && l.quote.includes(part))
      if (i < 0) { bad(`missed “${part}” in “${t}”`); continue }
      const [l] = left.splice(i, 1)
      const value = numbers[l.number]?.[2]
      if (l.number !== number) bad(`“${l.quote}” went to ${numbers[l.number]?.[0]}`)
      if (!validPhrasing(l)) { bad(`not usable: ${JSON.stringify(l)}`); continue }
      if (phrase(l, value) !== l.quote || t.split(l.quote).length !== 2) bad(`“${l.quote}” came back as “${phrase(l, value)}”`)
      if (/\b(one|\w+) (has|have) (cancelled|replied)/i.exec(phrase(l, l.threshold + 1))?.[1].toLowerCase() === 'one') bad(phrase(l, l.threshold + 1))
      if (/\b(1|one) (\w+ )?(seats|days|laptops|members|signatures|incidents|tickets)\b/i.test(phrase(l, l.threshold + 1))) bad(phrase(l, l.threshold + 1))
      lines.push('  ' + [value, l.threshold + 1, l.threshold, l.threshold - 14].map((v) => t.replace(l.quote, phrase(l, v))).join('\n      '))
    }
  })
  for (const l of left) bad(`shouldn’t connect “${l.quote}” to ${numbers[l.number]?.[0]}`)
  console.log(lines.join('\n'))
}
await Promise.all(Object.entries(CASES).filter(([name]) => !only || name === only).map((c) => run(c).catch((e) => { failed++; console.log(`\n${c[0]}: ${e.message}`) })))
console.log(`\n${total} statements, ${failed} problems`)
process.exitCode = failed ? 1 : 0
