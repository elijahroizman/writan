// How perf-compare.mjs judges a scenario from its measured pairs.
//
// `r` is a scenario's record: `metrics`, `pairs` ([main's JSON, this build's JSON]), `runs` (pairs
// attempted), `replaced` (attempts that don't count), `problems` and `baseProblems` (failed runs).

const value = (json, key) => {
  const v = key.split('.').reduce((o, k) => o?.[k], json)
  return typeof v === 'number' && Number.isFinite(v) ? v : null
}
const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b)
  if (!s.length) return null
  const mid = s.length >> 1
  return s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2
}

/**
 * Per metric: the medians, the median change across pairs, and how many pairs were past the
 * primary and subtle thresholds. Votes only when at least 2 of every 3 attempted pairs have
 * the metric. One with `mainCannot` is new instead of missing when that many have it here and
 * main's output says that main can't do it. A metric's ratios apply to its `key`, and its floors
 * to its `floorKey` if it has one.
 */
export function compare(r) {
  return r.metrics.map((m) => {
    const floorKey = m.floorKey ?? m.key
    // When `mainCannot(b)` holds, main skipped the feature being measured, so even metrics the
    // harness still records on both sides (memory, main-thread totals) reflect an unlike workload
    // on main and must be reported as new rather than compared against main.
    const unsupported = (b) => Boolean(m.mainCannot?.(b))
    // Main's value and this build's, then the same two for the floors.
    const pairs = r.pairs
      .filter(([b]) => !unsupported(b))
      .map(([b, h]) => [value(b, m.key), value(h, m.key), value(b, floorKey), value(h, floorKey)])
      .filter((values) => !values.includes(null))
    const worsePairs = pairs.filter(([b, h, bf, hf]) => h > b * m.ratio && hf - bf > m.floor).length
    const betterPairs = pairs.filter(([b, h, bf, hf]) => b > h * m.ratio && bf - hf > m.floor).length
    const subtleWorsePairs = pairs.filter(([b, h, bf, hf]) => h > b * m.subtleRatio && hf - bf > m.subtleFloor).length
    const base = median(pairs.map(([b]) => b))
    const head = median(pairs.map(([, h]) => h))
    const change = pairs.every(([b]) => b > 0) ? median(pairs.map(([b, h]) => (h - b) / b)) : null
    const diff = median(pairs.map(([b, h]) => h - b))
    // A WebKit run of this build that failed once was replaced, so it isn't an attempt.
    const attempts = r.runs - r.replaced
    const enough = pairs.length > 0 && pairs.length * 3 >= attempts * 2
    const alone = r.pairs.filter(([b, h]) => unsupported(b) && value(h, m.key) !== null)
    const isNew = !pairs.length && alone.length > 0 && alone.length * 3 >= attempts * 2
    const vote = (n) => enough && n * 3 >= attempts * 2
    const primaryWorse = vote(worsePairs)
    // Across the full expanded run (6+ attempts), catch consistent smaller regressions that stay
    // above the subtle threshold in all but at most one pair (e.g. 7 of 8) and in the medians.
    const medianPastSubtle = base !== null && head !== null && head > base * m.subtleRatio &&
      median(pairs.map(([, , , hf]) => hf)) - median(pairs.map(([, , bf]) => bf)) > m.subtleFloor
    const subtleWorse = !primaryWorse && enough && attempts >= 6 && subtleWorsePairs >= attempts - 1 && medianPastSubtle
    const suspect = worsePairs > 0 || subtleWorsePairs >= 2
    return {
      ...m,
      base,
      head: isNew ? median(alone.map(([, h]) => value(h, m.key))) : head,
      change,
      diff,
      pairs: pairs.length,
      worsePairs,
      subtleWorsePairs,
      isNew,
      alone: alone.length,
      missing: !enough && !isNew,
      worse: primaryWorse || subtleWorse,
      subtleWorse,
      suspect,
      better: vote(betterPairs),
    }
  })
}

/**
 * Whether no metric can fail any more, however the next `left` pairs turn out, so measuring them
 * can't change the verdict. Each adds at least one attempt and at most one worse pair.
 *
 * A failed run or a missing value so far means the scenario needs every pair: more of either
 * could still fail it, or it could recover.
 */
export function settled(r, left) {
  if (r.problems.length || r.baseProblems.length) return false
  const attempts = r.runs - r.replaced + left
  return compare(r).every((m) => {
    // A new one can't get worse, but can still turn out missing here.
    if (m.isNew) return m.alone * 3 >= attempts * 2
    if (m.pairs < r.pairs.length || !m.pairs) return false
    const primary = (m.worsePairs + left) * 3 >= attempts * 2
    const subtle = attempts >= 6 && m.subtleWorsePairs + left >= attempts - 1
    return !primary && !subtle
  })
}
