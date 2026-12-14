// Shared thresholds, paired alternating measurement runner, voting, and Markdown reporting for
// `scripts/perf-compare.mjs` (desktop browsers) and `scripts/perf-compare-ios.mjs` (iOS Simulator).

export const FIRST_PAIRS = 2
export const MORE_PAIRS = 4

export const RETAINED_MEM_METRIC = { key: 'retainedMb', unit: 'MB', ratio: 1.1, floor: 10 }
export const PEAK_MEM_METRIC = { key: 'peakMb', unit: 'MB', ratio: 1.25, floor: 40 }

// In one pair, a metric is worse when this build's value is over `ratio` times main's and more
// than `floor` above it. The floor is the smallest change a person could notice. WebKit and iOS
// Simulator on shared macOS runners vary about twice as much between runs of one build, so
// `relaxed` requires at least 1.5 times main's and twice the floor above it.
export const msMetric = (key, floor, ratio = 1.25, relaxed = false) =>
  relaxed ? { key, unit: 'ms', ratio: Math.max(ratio, 1.5), floor: floor * 2 } : { key, unit: 'ms', ratio, floor }

export const value = (json, key) => {
  const v = key.split('.').reduce((o, k) => o?.[k], json)
  return typeof v === 'number' && Number.isFinite(v) ? v : null
}

export const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b)
  if (!s.length) return null
  const mid = s.length >> 1
  return s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2
}

/**
 * Per metric: the medians, the median change across pairs, and how many pairs were past the
 * threshold. It votes only when at least 2 of every 3 attempted pairs have the metric.
 */
export function compare(r) {
  return r.metrics.map((m) => {
    const pairs = r.pairs.map(([b, h]) => [value(b, m.key), value(h, m.key)]).filter(([b, h]) => b !== null && h !== null)
    const worsePairs = pairs.filter(([b, h]) => h > b * m.ratio && h - b > m.floor).length
    const betterPairs = pairs.filter(([b, h]) => b > h * m.ratio && b - h > m.floor).length
    const base = median(pairs.map(([b]) => b))
    const head = median(pairs.map(([, h]) => h))
    const change = pairs.every(([b]) => b > 0) ? median(pairs.map(([b, h]) => (h - b) / b)) : null
    const diff = median(pairs.map(([b, h]) => h - b))
    // A run of this build that failed once and was replaced isn't an attempt.
    const attempts = r.runs - r.replaced
    const enough = pairs.length > 0 && pairs.length * 3 >= attempts * 2
    const vote = (n) => enough && n * 3 >= attempts * 2
    return {
      ...m,
      base,
      head,
      change,
      diff,
      pairs: pairs.length,
      worsePairs,
      missing: !enough,
      worse: vote(worsePairs),
      suspect: worsePairs > 0,
      better: vote(betterPairs),
    }
  })
}

export function createResults(scenarios) {
  return scenarios.map((s) => ({
    ...s,
    pairs: [],
    problems: [],
    baseProblems: [],
    runs: 0,
    retries: 0,
    replaced: 0,
    recovered: false,
  }))
}

/**
 * Runs warm-up + alternating pairs for each scenario, repeating suspect scenarios so transient
 * runner noise neither fails the check nor hides a real regression.
 */
export async function runPairedScenarios({
  results,
  firstPairs = FIRST_PAIRS,
  morePairs = MORE_PAIRS,
  allowed = 0,
  trackWarmUpFailure = false,
  measureRun,
  log = (msg) => console.log(msg),
}) {
  const warmUp = []
  if (results.length) {
    for (const isHead of [false, true]) {
      const { problem } = await measureRun(results[0], isHead, { warmUp: true })
      if (problem && trackWarmUpFailure && isHead) results[0].problems.push(`warm-up: ${problem}`)
      else if (problem && trackWarmUpFailure) warmUp.push(`main's build failed its warm-up: ${problem}`)
    }
  }

  const pair = async (r) => {
    // A replacement keeps the order of the pair it replaces.
    const headFirst = (r.runs - r.replaced) % 2 === 1
    r.runs++
    const got = {}
    for (const isHead of headFirst ? [true, false] : [false, true]) {
      const { json, problem } = await measureRun(r, isHead, { warmUp: false })
      if (problem) (isHead ? r.problems : r.baseProblems).push(problem)
      else if (isHead && r.problems.length) r.recovered = true
      got[isHead ? 'head' : 'base'] = json
    }
    if (got.base && got.head) r.pairs.push([got.base, got.head])
    return !!(got.base && got.head)
  }

  // A pair this build failed can be replaced up to `allowed` times per scenario; another failure
  // fails the check.
  const attempt = async (r) => {
    const failed = r.problems.length
    if (await pair(r)) return
    if (r.problems.length > failed && r.problems.length <= allowed) {
      r.replaced++
      await attempt(r)
    }
  }

  // A pair main's build failed is tried again, twice at most per scenario. These retries count as
  // attempts, so they can't shrink the vote.
  const measure = async (r) => {
    const done = r.pairs.length
    await attempt(r)
    if (r.pairs.length === done && r.problems.length <= allowed && r.retries < 2) {
      r.retries++
      await attempt(r)
    }
  }

  for (const r of results) {
    log(`Measuring ${r.name}`)
    for (let i = 0; i < firstPairs; i++) await measure(r)
  }
  for (const r of results.filter((r) => r.problems.length <= allowed && compare(r).some((m) => m.suspect))) {
    log(`Measuring ${r.name} ${morePairs} more times`)
    for (let i = 0; i < morePairs; i++) await measure(r)
  }
  return { warmUp }
}

export const fmt = (v, unit) =>
  v === null
    ? 'n/a'
    : unit === 'B'
      ? `${Math.round(v / 1024)} KB`
      : unit === 'MB'
        ? `${Math.round(v)} MB`
        : `${Math.round(v * 10) / 10} ms`

export function formatReport({ heading, results, allowed = 0, note = '', warmUp = [], extraFailures = [] }) {
  const lines = [
    `## ${heading}`,
    '',
    '| Scenario | Metric | main | this PR | Change | Pairs worse |',
    '| --- | --- | ---: | ---: | --- | ---: |',
  ]
  const regressions = []
  const failures = [...extraFailures]
  const failedOnce = []
  for (const r of results) {
    if (r.problems.length > allowed) failures.push(`${r.name}: ${r.problems.join(' Then: ')}`)
    else if (r.problems.length && !r.recovered) failures.push(`${r.name}: no later run of this build finished: ${r.problems[0]}`)
    else if (r.problems.length) failedOnce.push(`${r.name}: ${r.problems[0]}`)
    // Main's build couldn't run it. If this pull request adds the scenario, the maintainer can
    // merge past this.
    if (!r.pairs.length) {
      failures.push(
        r.problems.length
          ? `${r.name}: no pair finished on both builds${r.baseProblems.length ? `. main: ${r.baseProblems[0]}` : ''}`
          : `${r.name}: main's build failed every run: ${r.baseProblems[0]}`,
      )
    }
    for (const m of compare(r)) {
      if (r.pairs.length && m.missing) failures.push(`${r.name}: ${m.key} is missing from too many runs`)
      const signed = (v, text) => `${v > 0 ? '+' : ''}${text}`
      const pct = m.change !== null ? signed(m.change, `${Math.round(m.change * 100)}%`) : m.diff !== null ? signed(m.diff, fmt(m.diff, m.unit)) : null
      const change = m.worse ? `**${pct}, worse**` : m.better ? `${pct}, better` : pct === null ? '' : `${pct}, within noise`
      if (m.worse) regressions.push(`${r.name} ${m.key}: ${fmt(m.base, m.unit)} on main, ${fmt(m.head, m.unit)} here`)
      lines.push(`| ${r.name} | ${m.key} | ${fmt(m.base, m.unit)} | ${fmt(m.head, m.unit)} | ${change} | ${m.worsePairs} of ${r.runs - r.replaced} |`)
    }
  }
  lines.push('', `Change is the median change across pairs.${note ? ` ${note}` : ''}`, '')
  if (warmUp.length) lines.push(...warmUp.map((w) => w.replace(/\n/g, ' ')), '')
  if (failures.length) lines.push('Measurement failed:', '', ...failures.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (failedOnce.length) lines.push('Failed once on this build, then ran:', '', ...failedOnce.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (regressions.length) lines.push('Worse than main:', '', ...regressions.map((r) => `- ${r}`), '')
  else if (!failures.length) lines.push('Nothing measured is worse than main.')
  const report = lines.join('\n') + '\n'
  return { report, failures, regressions, failedOnce, ok: failures.length === 0 && regressions.length === 0 }
}
