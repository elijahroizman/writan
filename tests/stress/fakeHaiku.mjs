// Stands in for Haiku in the Living Documents tests: the same answers every time, without a call.
// Whether the real one gives good answers is tests/stress/living-haiku.mjs. Pass it to launch() as
// `init`, or call it from one.
export function fakeHaiku() {
  localStorage.setItem('workspace.analytics', 'false')
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 3, autosave: { enabled: false, kinds: {} }, labs: { livingDocuments: true } }))
  const rules = [
    ['Available', /We have (?:\w+ seats? left|no seats)/, () => ({ above: 'We have {words} seat{s} left', one: 'We have one seat left', equal: "We're fully booked", below: "We're over capacity by {amount}" })],
    ['Available', /We're fully booked/, () => ({ above: 'We have {words} seats left', one: 'We have one seat left', equal: "We're fully booked", below: "We're over capacity by {amount}" })],
    ['Remaining', /We're \$[\d.]+ (?:under|over) budget/, () => ({ above: "We're ${amount} under budget", one: "We're $1 under budget", equal: "We're on budget", below: "We're ${amount} over budget" })],
    ['Days ahead', /(We(?:'re| are)(?: now)?) \w+ days? (?:ahead of|behind) schedule/, ([, we]) => ({ above: `${we} {words} days ahead of schedule`, one: `${we} one day ahead of schedule`, equal: `${we} on schedule`, below: `${we} {words} day{s} behind schedule` })],
    ['Members', /The team has \d+ members?/, () => ({ above: 'The team has {amount} members', one: 'The team has 1 member', equal: 'The team has no members', below: 'The team has no members' })],
  ]
  const asked = (window.__haiku = { questions: [], delay: 0, fail: null, slips: 0 })
  const internals = window.__TAURI_INTERNALS__
  const invoke = internals.invoke
  internals.invoke = async (cmd, args, opts) => {
    if (cmd !== 'living_connect') return invoke(cmd, args, opts)
    const question = JSON.parse(args.input)
    asked.questions.push(question)
    await new Promise((r) => setTimeout(r, asked.delay))
    if (asked.fail) throw asked.fail
    const links = []
    for (const [id, text] of question.text) {
      if (!question.check.includes(id)) continue
      for (const [row, pattern, wording] of rules) {
        const found = pattern.exec(text)
        const number = found && question.numbers.find((n) => n.row === row)
        if (number) links.push({ text: id, number: number.id, quote: found[0], threshold: 0, ...wording(found) })
      }
    }
    // A wording that doesn't give the sentence back.
    if (links.length && asked.slips-- > 0) for (const l of links) l.above = l.one = l.equal = l.below = 'Not {amount} what it says'
    return JSON.stringify({ links })
  }
}
