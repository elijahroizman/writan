// Guesses which scenarios a pull request will be compared on, from the files that differ between
// the two builds, so CI starts only as many performance jobs as it needs and fills them evenly.
//
// Only the number of jobs and what goes in each depends on this. perf-compare.mjs still decides
// whether to compare a scenario from the files it really loads, so a wrong guess makes a job take
// longer and never leaves anything out.
import { codeOf } from './perf-same.mjs'

/** The scenario types that load each engine. A changed file that isn't an engine's may be in any. */
const LOADED_BY = {
  sheets: /xlsx|^tab-lifecycle$/,
  convert: /csv|^(convert|markdown|ocr-docx|pdf-docx)$/,
  slides: /^ppt|^(media-pictures|pdf-export|tab-lifecycle)$/,
  word: /^docx|^(big-paste|tiff-png|media-pictures|pdf-export|pdf-text|restored-commands|startup-multi-recent|tab-lifecycle)$/,
  pdf: /-pdf|^pdf-(export|text)$/,
  math: /^markdown$/,
  ppt: /^ppt$/,
  import: /^import$/,
  images: /^(tiff-png|media-pictures)$/,
}
/** Seconds of measuring per job. Each job also takes about 40 s to set up. */
const PER_JOB = 110

/** Whether a scenario of this type probably runs code that differs between two builds. */
export function likelyChanged(mainDir, thisDir) {
  const main = codeOf(mainDir)
  const changed = codeOf(thisDir).files.filter((f) => /^\/(assets\/|index\.html$)/.test(f.name) && !main.has(f))
  const engines = changed.map((f) => LOADED_BY[/\/office_([a-z]+)_(?:wasm|on_demand)/.exec(f.name)?.[1]])
  if (engines.includes(undefined)) return () => true
  return (type) => engines.some((types) => types.test(type))
}

/** Seconds a scenario takes when compared (6 runs), or when it runs once. */
export const cost = (seconds, compared) => (compared ? seconds : seconds / 6)

/** How many jobs `seconds` of measuring needs, up to `most`. */
export const jobsFor = (seconds, most) => Math.min(most, Math.max(1, Math.ceil(seconds / PER_JOB)))
