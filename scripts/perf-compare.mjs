// Compares the performance corpus between two production builds on one machine, so CI notices
// when a pull request makes the app slower, jankier, or heavier than main.
//
// Each scenario runs as pairs: one run on each build, in alternating order so neither build
// always gets the warmer machine. Every scenario gets 3 pairs. One where a metric crosses the
// primary threshold in any pair, or crosses the tighter subtle threshold in at least 2 of 3 pairs,
// gets up to 5 more pairs (8 total, 4 in each order), and stops once none of its metrics can still
// fail. A metric fails when:
//   - it crosses the primary threshold in at least 2 of every 3 attempted pairs (6 of 8), or
//   - across at least 6 attempted pairs, it crosses the subtle threshold in all but at most one
//     pair (7 of 8) and the medians also cross the subtle threshold.
//
// A scenario's first run is on this build. If every file that run loaded is the same code in main's
// build (perf-same.mjs), main would do exactly the same work, so it isn't compared: that run still
// has to finish within the budgets. --all compares every scenario anyway.
//
// Memory is the PSS of the page's renderer processes, with Chromium on Linux only: what they
// still hold after full collections at the end of the scenario, and their peak, sampled every
// 50 ms. Main-thread long tasks and animation-frame gaps are compared in Chromium as well.
//
// Build both with VITE_TEST_HOOKS=1, then:
//   node scripts/perf-compare.mjs [--webkit] [--all] [--shard=k/n] <main's dist> <this dist>
//
// With --jobs, it prints the numbers of the jobs CI should split the comparison into instead, as
// JSON, for --shard (perf-size.mjs).
//
// It runs Chromium, or WebKit with --webkit, which is the engine of the Mac and Linux apps. PERF_BUDGET_*
// limits apply to this build in Chromium only. WebKit and other systems than Linux compare
// timings and bytes only.
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { appendFileSync, existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { descendants, pageMemoryMb, withEnv } from '../tests/stress/perf/pss.mjs'
import { sameCode } from './perf-same.mjs'
import { cost, jobsFor, likelyChanged } from './perf-size.mjs'
import { compare, settled } from './perf-verdict.mjs'
import { compareWasmBuilds } from './perf-wasm.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const args = process.argv.slice(2)
const webkit = args.includes('--webkit')
const compareAll = args.includes('--all')
const shardArg = args.find((a) => a.startsWith('--shard='))?.slice(8)
const listShardsArg = args.find((a) => a.startsWith('--list-shards='))?.slice(14)
const dirs = args.filter((a) => !a.startsWith('--')).map((d) => resolve(d))

let shard = null
if (shardArg) {
  const match = /^(\d+)\/(\d+)$/.exec(shardArg)
  const index = Number(match?.[1])
  const total = Number(match?.[2])
  if (!match || index < 1 || total < 1 || index > total) {
    throw new Error(`Invalid --shard=${shardArg}; expected k/n with 1 <= k <= n`)
  }
  shard = { index, total }
}

const fixtures = `${root}tests/stress/perf/generated/`
const HOST = '127.0.0.1'
const FIRST_PAIRS = 3
const MORE_PAIRS = 5
const RUN_TIMEOUT_MS = 180_000
const linux = process.platform === 'linux'
const engine = webkit ? 'WebKit' : 'Chromium'
// How many runs of this build may fail per scenario. See measure() below.
const allowed = webkit ? 1 : 0
const os = { linux: 'Linux', darwin: 'macOS', win32: 'Windows' }[process.platform] ?? process.platform

// In one pair, a metric is worse when this build's value is over `ratio` times main's and more
// than `floor` above it. A tighter subtle threshold catches consistent smaller regressions across
// 7 of 8 alternating pairs (e.g. a +10-15% slowdown that misses the primary bar). WebKit varies
// more between runs of one build, so its timing ratios and floors stay wider.
const ms = (key, floor, ratio = 1.15) => {
  const primaryRatio = webkit ? Math.max(ratio, 1.3) : ratio
  const primaryFloor = webkit ? Math.round(floor * 1.5) : floor
  const subtleRatio = webkit ? Math.max(1 + (ratio - 1) * 0.5, 1.2) : 1 + (ratio - 1) * 0.5
  const subtleFloor = webkit ? floor : Math.max(0.5, Math.round(floor * 5) / 10)
  return { key, unit: 'ms', ratio: primaryRatio, floor: primaryFloor, subtleRatio, subtleFloor }
}
const bytes = (key, floor, ratio = 1.02) => ({
  key,
  unit: 'B',
  ratio,
  floor,
  subtleRatio: 1 + (ratio - 1) * 0.5,
  subtleFloor: Math.round(floor * 0.5),
})
const mem = linux && !webkit
  ? [
      { key: 'retainedMb', unit: 'MB', ratio: 1.07, floor: 6, subtleRatio: 1.035, subtleFloor: 4 },
      { key: 'peakMb', unit: 'MB', ratio: 1.12, floor: 15, subtleRatio: 1.04, subtleFloor: 10 },
    ]
  : []
// Main-thread stall checks catch optimizations that trade total time for long UI freezes.
// Browsers report only tasks of 50 ms or more, so a long task's floor applies to the time past
// 50 ms: one going from 49 to 51 ms got 2 ms slower, not 51.
// WebKit does not expose PerformanceObserver longtask entries and batches headless rAF frames.
const mt = !webkit
  ? [
      { ...ms('mainThread.total.longTaskTotalMs', 35, 1.25), floorKey: 'mainThread.total.longTaskTotalPast50Ms' },
      { ...ms('mainThread.total.longTaskMaxMs', 25, 1.25), floorKey: 'mainThread.total.longTaskMaxPast50Ms' },
      ms('mainThread.total.rafMaxGapMs', 35, 1.35),
    ]
  : []

// The first key runs code the browser hasn't compiled yet, so it varies most: on CI, medians of one
// build were up to 3.5 ms apart. What makes every key slower shows in the others.
const typing = [ms('medianKeyMs', 1), ms('p90KeyMs', 2, 1.35), ms('firstKeyMs', 6, 1.5)]

// A metric with `mainCannot` may be missing on main's side, and only there, when main's own output says it can't do what
// that measures yet: here, edit the text in a box. This build still has to have it.
const noBoxes = (main) => main.inBox === null
// Or save a scanned PDF with its text.
const noTextCopy = (main) => main.textCopy === null
// Or draw a table's slicers.
const noSlicers = (main) => main.slicers === 0
// Or pick in them.
const noPicking = (main) => main.picks === null
// Or draw radar, stock, bubble and surface charts.
const noChartKinds = (main) => main.kindsMs === null
// Or change shapes on a sheet.
const noShapeEdits = (main) => main.moveMs === null
// Or make sparklines.
const noSparklines = (main) => main.sparksMs === null
// Or have a table take in what's typed under it.
const noGrowing = (main) => main.growMs === null
// Or change PivotTables.
const noPivots = (main) => main.changeMs === null
// Or open and save files protected with a password.
const noPasswords = (main) => main.unlocks === null
// Or open another app's files.
const noImport = (main) => main.converts === null
// Or keep the undo history when an agent joins.
const noKeptHistory = (main) => main.historyMs === null
// Or change a Word document's styles.
const noStyles = (main) => main.changeMs === null
// Or put borders and shading on its paragraphs.
const noBorders = (main) => main.borderAllMs === null
// Or change how its lists number their levels.
const noLists = (main) => main.relistMs === null
// Or put a table in a style.
const noTableStyles = (main) => main.tableStyleMs === null
// Or find a PDF's tables with the network.
const noTableModel = (main) => main.tableModel === false
// Or read its formulas.
const noMathModel = (main) => main.mathModel === false
// Or fill cells from one formula.
const noArrays = (main) => main.arrays === false
// Or show the comments on cells.
const noComments = (main) => main.comments === null
const noAnimations = (main) => main.animations === null
const noCopiedSlides = (main) => main.copies === null
const noCopies = (main) => main.copyMs === null
// Or print a workbook.
const noSheetPrint = (main) => main.prints === null

// `seconds` is how long CI takes to measure the scenario in Chromium and in WebKit, so --shard=k/n
// packs shards that finish together. It only has to be roughly right: for a new scenario, copy one
// like it.
const ALL_SCENARIOS = [
  // Startup, onboarding, dialogs, and restored workspace commands
  { name: 'startup', type: 'startup', seconds: [25, 22], metrics: [bytes('encodedBytes', 4096), ms('appMs', 20), ms('homeLayoutMs', 14), ...mt, ...mem] },
  { name: 'startup with multiple recent Office formats', type: 'startup-multi-recent', seconds: [26, 24], metrics: [bytes('encodedBytes', 16384), ms('appMs', 20), ms('homeLayoutMs', 14), ...mt, ...mem] },
  { name: 'first launch to focused Continue', type: 'welcome', seconds: [8, 7], metrics: [ms('appMs', 20), ms('focusMs', 20), ...mem] },
  { name: 'Home Join click to focused code field', type: 'join', seconds: [29, 26], metrics: [ms('appMs', 20), ms('focusMs', 20), ...mem] },
  { name: 'first workspace commands after restore', type: 'restored-commands', seconds: [8, 17], metrics: [ms('historyMs', 20), ms('convertMs', 20), ms('focusMs', 20), ...mem] },
  { name: 'folder sidebar, a normal folder and one of 5,000 files', type: 'folder-sidebar', seconds: [36, 54], metrics: [ms('normalShowMs', 4), ms('normalOpenMs', 3), ms('bigShowMs', 6), ms('bigScrollMs', 60), ...mt, ...mem] },

  // Word: normal, equations, comments, table typing, long, large paste, PDF export
  { name: 'normal Word document', type: 'docx', file: 'normal-document.docx', seconds: [10, 17], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'normal Word document in Arial Narrow', type: 'docx', file: 'narrow-document.docx', seconds: [10, 21], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word document in two columns', type: 'docx-columns', file: 'columns-document.docx', seconds: [11, 16], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ms('firstColumnKeyMs', 1), ms('secondColumnKeyMs', 1), ms('keyP95Ms', 2, 1.35), ms('caretMoveMedianMs', 1), ...mt, ...mem] },
  { name: 'Word document in columns of two widths', type: 'docx-columns', file: 'uneven-columns-document.docx', seconds: [12, 17], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ms('firstColumnKeyMs', 1), ms('secondColumnKeyMs', 1), ms('keyP95Ms', 2, 1.35), ms('caretMoveMedianMs', 1), ...mt, ...mem] },
  { name: 'long Word document in columns of two widths', type: 'docx-columns', file: 'long-uneven-columns-document.docx', seconds: [12, 20], metrics: [ms('fullLayoutMs', 30), ms('firstColumnKeyMs', 1), ms('secondColumnKeyMs', 1), ms('keyP95Ms', 2, 1.35), ...mt, ...mem] },
  { name: 'Word document with floating tables, drop caps and line numbers', type: 'docx', file: 'designed-document.docx', seconds: [11, 17], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word document with equations', type: 'docx', file: 'equations-document.docx', seconds: [12, 17], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word document with text boxes', type: 'docx', file: 'text-boxes-document.docx', seconds: [9, 18], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word newsletter with boxes placed on the page', type: 'docx-columns', file: 'newsletter-document.docx', seconds: [12, 19], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ms('firstColumnKeyMs', 1), ms('secondColumnKeyMs', 1), ms('keyP95Ms', 2, 1.35), ms('caretMoveMedianMs', 1), ...mt, ...mem] },
  { name: 'Word typing in text boxes with gradients and shadows', type: 'docx-drawings', file: 'drawings-document.docx', seconds: [18, 23], metrics: [ms('firstPaintMs', 18), { ...ms('boxKeyMs', 1), mainCannot: noBoxes }, { ...ms('boxKeyP95Ms', 2, 1.35), mainCannot: noBoxes }, ...mt, ...mem] },
  { name: 'Word document with SmartArt', type: 'docx', file: 'smartart-document.docx', seconds: [10, 18], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word document with a chart', type: 'docx', file: 'chart-document.docx', seconds: [9, 16], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 18), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Word table in a long report', type: 'docx-table', seconds: [9, 12], metrics: [ms('tabMs', 8), ms('enterMs', 8), ...mem] },
  { name: 'Word table put in a style', type: 'docx-table-style', seconds: [9, 12], metrics: [{ ...ms('tableStyleMs', 10), mainCannot: noTableStyles }] },
  { name: 'normal Word document, frames while typing, moving the caret and scrolling', type: 'docx-frames', file: 'normal-document.docx', seconds: [14, 40], metrics: [ms('typeFrameMs', 3), ms('caretFrameMs', 3), ms('scrollFrameMs', 3), ...mt, ...mem] },
  { name: 'Word document with comments', type: 'docx-comments', file: 'comments-document.docx', seconds: [38, 67], metrics: [ms('firstPaintMs', 18), ms('commentsReadyMs', 20), ...typing, ms('relocateMs', 15), ms('saveMs', 15), ...mt, ...mem] },
  { name: 'annotated Word report with notes and marks', type: 'docx-annotated', file: 'annotated-report.docx', seconds: [13, 30], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 30), ms('caretMovesMs', 10), ms('caretMoveMedianMs', 1), ms('typingMedianMs', 1), ms('enterMedianMs', 2, 1.35), ms('noteMarkMedianMs', 8), ms('findMs', 10), ms('scrollMs', 25, 1.35), ...mt, ...mem] },
  { name: 'Word tracked changes list, typing and caret moves', type: 'docx-revisions', file: 'tracked-report.docx', seconds: [15, 21], metrics: [ms('fullLayoutMs', 25), ms('caretMoveMedianMs', 1), ms('typingMedianMs', 1), ms('typingP95Ms', 2, 1.35), ms('trackedKeyMedianMs', 1), { key: 'revisionsCalls', unit: 'calls', ratio: 1, floor: 0, subtleRatio: 1, subtleFloor: 0 }, ...mt, ...mem] },
  { name: 'long Word document with the tracked changes list', type: 'docx-revisions', file: 'large-document.docx', seconds: [12, 19], metrics: [ms('fullLayoutMs', 30), ms('caretMoveMedianMs', 1), ms('typingMedianMs', 1), ms('typingP95Ms', 2, 1.35), ms('trackedKeyMedianMs', 1), { key: 'revisionsCalls', unit: 'calls', ratio: 1, floor: 0, subtleRatio: 1, subtleFloor: 0 }, ...mt, ...mem] },
  { name: 'Word paragraph formatting, one paragraph and all', type: 'docx-paragraphs', seconds: [12, 37], metrics: [ms('tenMovesMs', 2), ms('formatAllMs', 10), ms('undoAllMs', 10), { ...ms('borderAllMs', 10), mainCannot: noBorders }, ...mt, ...mem] },
  { name: 'normal Word document, putting text in styles and changing one', type: 'docx-styles', file: 'normal-document.docx', seconds: [8, 14], metrics: [ms('applyMs', 2), { ...ms('changeMs', 10), mainCannot: noStyles }, ...mt, ...mem] },
  { name: 'AI agent editing a shared Word document', type: 'docx-agent', file: 'normal-document.docx', seconds: [10, 12], metrics: [ms('receiveMs', 25), ms('receiveMedianMs', 1), ms('receiveP90Ms', 2, 1.35), ...mt, ...mem] },
  { name: 'agent joining a Word document after 100 edits', type: 'agent-join', file: 'normal-document.docx', seconds: [10, 12], metrics: [ms('joinMs', 25), { ...ms('historyMs', 15), mainCannot: noKeptHistory }, ...mt, ...mem] },
  { name: 'agent joining a deck after 100 edits', type: 'agent-join', file: 'normal-deck.pptx', seconds: [10, 12], metrics: [ms('joinMs', 25), { ...ms('historyMs', 15), mainCannot: noKeptHistory }, ...mt, ...mem] },
  { name: 'agent joining a workbook after 100 edits', type: 'agent-join', file: 'normal-sheet.xlsx', seconds: [10, 12], metrics: [ms('joinMs', 25), { ...ms('historyMs', 15), mainCannot: noKeptHistory }, ...mt, ...mem] },
  { name: 'Word numbered contract, a clause put in at the top', type: 'docx-clauses', seconds: [9, 15], metrics: [ms('renumberMedianMs', 4), { ...ms('relistMs', 10), mainCannot: noLists }, ...mt, ...mem] },
  { name: 'guest typing in a shared Word document, 200 ms from the relay', type: 'docx-guest', file: 'normal-document.docx', seconds: [27, 27], metrics: [ms('arriveMs', 300), ms('keyMedianMs', 1), ...mt, ...mem] },
  { name: 'guest back in a shared Word document after typing offline', type: 'docx-return', file: 'normal-document.docx', seconds: [12, 12], metrics: [ms('returnMs', 25), ...mt, ...mem] },
  { name: 'Word typing above a table', type: 'docx-typing', seconds: [16, 16], metrics: [ms('medianKeyMs', 1), ms('p95KeyMs', 2), ...mem] },
  { name: 'normal Word document from a server, typing', type: 'docx-server', seconds: [69, 77], metrics: [ms('medianKeyMs', 1), ms('p95KeyMs', 2), bytes('keptBytes', 1024, 1.1), ...mt, ...mem] },
  { name: 'Word large table, typing and scrolling', type: 'docx-large-table', seconds: [12, 19], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 30), ms('cellKeyMedianMs', 1), ms('cellKeyP95Ms', 2, 1.35), ms('headingKeyMedianMs', 1), ms('scrollMs', 25, 1.35), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'Word table with rows that go on over pages', type: 'docx-large-table', file: 'tall-rows-document.docx', seconds: [12, 20], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 30), ms('cellKeyMedianMs', 1), ms('cellKeyP95Ms', 2, 1.35), ms('headingKeyMedianMs', 1), ms('scrollMs', 25, 1.35), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'long Word document', type: 'docx', seconds: [10, 18], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 30), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'Word manual with running heads and chapter page numbers', type: 'docx', file: 'running-heads.docx', seconds: [11, 23], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 25), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 10), ...mt, ...mem] },
  { name: '300-page Word document with a table of contents', type: 'docx', file: 'contents-document.docx', seconds: [11, 24], metrics: [ms('firstPaintMs', 18), ms('fullLayoutMs', 30), ...typing, ms('pasteMs', 10), ms('scrollMs', 25, 1.35), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'long Word document, large paste', type: 'big-paste', seconds: [9, 14], metrics: [ms('pasteMs', 15), ...mt, ...mem] },
  { name: 'normal Word document to PDF', type: 'docx-pdf', file: 'normal-document.docx', seconds: [10, 14], metrics: [ms('exportMs', 20), ...mt, ...mem] },
  { name: 'repeat Word PDF export with missing fonts', type: 'docx-pdf-repeat', file: 'normal-document.docx', seconds: [9, 14], metrics: [ms('exportMs', 20), { key: 'fontCalls', unit: 'calls', ratio: 1, floor: 0, subtleRatio: 1, subtleFloor: 0 }, ...mt, ...mem] },
  { name: 'edited Word document to PDF', type: 'docx-pdf', seconds: [12, 18], metrics: [ms('exportMs', 25), ...mt, ...mem] },

  // Markdown: normal, equations, and long (open, live typing, preview, scroll, save, DOCX export)
  { name: 'short note', type: 'markdown', file: 'normal-notes.md', seconds: [16, 21], metrics: [ms('firstPaintMs', 18), ms('medianKeyMs', 3, 1.35), ms('p99KeyMs', 8, 1.5), ms('medianPreviewMs', 14), ms('scrollMedianMs', 20, 1.35), ms('saveMs', 8), ms('exportMs', 15), ...mt, ...mem] },
  { name: 'note with equations', type: 'markdown', file: 'equations-notes.md', seconds: [16, 21], metrics: [ms('firstPaintMs', 18), ms('mathPaintMs', 20), ms('medianKeyMs', 3, 1.35), ms('p99KeyMs', 8, 1.5), ms('medianPreviewMs', 14), ms('scrollMedianMs', 20, 1.35), ms('saveMs', 8), ms('exportMs', 15), ...mt, ...mem] },
  { name: 'long note', type: 'markdown', seconds: [21, 30], metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 6, 1.35), ms('p99KeyMs', 12, 1.5), ms('medianPreviewMs', 14), ms('scrollMedianMs', 20, 1.35), ms('saveMs', 10), ms('exportMs', 20), ...mt, ...mem] },
  { name: 'long note preview Find', type: 'markdown-find', file: 'large-notes.md', seconds: [12, 14], metrics: [ms('queryMs', 12), ms('navigationMs', 12), ...mt, ...mem] },

  // Spreadsheets: normal, large, formula cascades, PDF and CSV exports, and Copy as Markdown
  { name: 'normal workbook', type: 'xlsx', file: 'normal-sheet.xlsx', seconds: [9, 10], metrics: [ms('firstPaintMs', 18), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'formatting inside cells', type: 'xlsx', file: 'footnoted-sheet.xlsx', seconds: [11, 12], metrics: [ms('firstPaintMs', 18), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'large sheet', type: 'xlsx', seconds: [12, 14], metrics: [ms('firstPaintMs', 20), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 15), ...mt, ...mem] },
  { name: 'Excel-saved workbook', type: 'excel-xlsx', seconds: [13, 15], metrics: [ms('firstPaintMs', 18), ...typing, ms('editPaintMs', 2), ms('scrollPaintMs', 10, 1.35), ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'frozen header row and column', type: 'excel-xlsx', file: 'frozen-sheet.xlsx', seconds: [12, 16], metrics: [ms('firstPaintMs', 18), ...typing, ms('editPaintMs', 2), ms('scrollPaintMs', 10, 1.35), ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'accounting formats and dotted labels', type: 'excel-xlsx', file: 'accounting-sheet.xlsx', seconds: [13, 17], metrics: [ms('firstPaintMs', 18), ...typing, ms('editPaintMs', 2), ms('scrollPaintMs', 10, 1.35), ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'text boxes, check boxes and merged cells', type: 'excel-xlsx', file: 'shapes-sheet.xlsx', seconds: [14, 16], metrics: [ms('firstPaintMs', 18), ...typing, ms('editPaintMs', 2), ms('scrollPaintMs', 10, 1.35), ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'filtered workbook', type: 'xlsx', file: 'filtered-sheet.xlsx', seconds: [10, 11], metrics: [ms('firstPaintMs', 18), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: "others' rows in a shared, filtered workbook", type: 'xlsx-receive', seconds: [20, 18], metrics: [ms('rowMedianMs', 4), ms('shownRowsMs', 20), ...mt, ...mem] },
  { name: 'undo and redo a 20,000-row paste', type: 'xlsx-undo', seconds: [8, 10], metrics: [ms('pasteMs', 8), ms('undoMs', 5), ms('redoMs', 5), ...mt, ...mem] },
  { name: 'sort, filter, copy and paste a 5,000-row list', type: 'xlsx-list', seconds: [14, 12], metrics: [ms('sortMs', 10), ms('filterMs', 4), ms('selectMs', 2), ms('copyMs', 10), ms('pasteMs', 10), ms('columnFormatMs', 5), ...mt, ...mem] },
  { name: 'hide and fold a 5,000-row list', type: 'xlsx-outline', seconds: [11, 11], metrics: [ms('hideMs', 10), ms('foldMs', 10), ...mt, ...mem] },
  { name: 'type beside charts of a 5,000-row list', type: 'xlsx-charts', seconds: [25, 21], metrics: [ms('editMs', 3), ms('filteredEditMs', 3), ...mt, ...mem] },
  { name: 'type beside a combo chart with a trendline, a radar, a surface and bubbles', type: 'xlsx-chart-kinds', seconds: [9, 9], metrics: [ms('kindsMs', 6), ...mt, ...mem].map((m) => ({ ...m, mainCannot: noChartKinds })) },
  { name: 'make sparklines for 1,000 rows and type beside them', type: 'xlsx-sparklines', seconds: [9, 9], metrics: [ms('sparksMs', 15), ms('recolorMs', 10), ms('sparkEditMs', 3), ...mt, ...mem].map((m) => ({ ...m, mainCannot: noSparklines })) },
  { name: 'type in a 1,000-row table and rows under it', type: 'xlsx-table-rows', seconds: [9, 9], metrics: [ms('tableEditMs', 3), { ...ms('growMs', 6), mainCannot: noGrowing }, ...mt, ...mem] },
  { name: 'move and color text boxes on a sheet', type: 'xlsx-shape-edits', file: 'shapes-sheet.xlsx', seconds: [10, 10], metrics: [ms('moveMs', 6), ms('colorMs', 10), ...mt, ...mem].map((m) => ({ ...m, mainCannot: noShapeEdits })) },
  { name: 'pivot a 5,000-row list', type: 'xlsx-pivot', seconds: [24, 22], metrics: [ms('editMs', 3), ...[ms('changeMs', 10), ms('refreshMs', 15), ...mt, ...mem].map((m) => ({ ...m, mainCannot: noPivots }))] },
  { name: 'type beside the slicers of a 5,000-row table', type: 'xlsx-slicers', seconds: [19, 18], metrics: [{ ...ms('editMs', 3), mainCannot: noSlicers }, { ...ms('filterMs', 6), mainCannot: noSlicers }, ...mt, ...mem] },
  { name: 'pick in a slicer of a 5,000-row table', type: 'xlsx-slicer-picks', seconds: [11, 11], metrics: [ms('pickMs', 6), ...(mem.length ? [{ ...mem[1], key: 'picksPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noPicking })) },
  { name: 'type, add rows, comment and copy in a list with 400 comments and 500 links', type: 'xlsx-comments', seconds: [12, 12], metrics: [ms('editMs', 3), ms('rowMs', 6), ms('saveMs', 20), { ...ms('addMs', 6), mainCannot: noComments }, { ...ms('commentSaveMs', 30), mainCannot: noComments }, { ...ms('copyMs', 30), mainCannot: noCopies }, ...(mem.length ? [{ ...mem[1], key: 'commentsPeakMb', mainCannot: noComments }] : []), ...mt] },
  { name: 'formulas that fill cells beside a list', type: 'xlsx-arrays', seconds: [9, 10], metrics: [ms('typeMs', 15), ms('editMs', 4), ...(mem.length ? [{ ...mem[1], key: 'arraysPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noArrays })) },
  { name: 'look up and skip shared formulas during replacement', type: 'xlsx-groups', seconds: [11, 10], metrics: [ms('lookupMs', 4), ms('replaceMs', 5), ...mt, ...mem] },
  { name: '50,000 shared formulas', type: 'shared-xlsx', seconds: [9, 9], metrics: [ms('firstPaintMs', 20), ms('editMedianMs', 3), ...mt, ...mem] },
  { name: 'structured table formulas', type: 'structured-xlsx', seconds: [8, 8], metrics: [ms('firstPaintMs', 20), ms('editMedianMs', 1), ...mt, ...mem] },
  { name: 'sales summary', type: 'sales-xlsx', seconds: [8, 8], metrics: [ms('firstPaintMs', 20), ms('editMedianMs', 3), ...mt, ...mem] },
  { name: 'running totals, shares and ranks of 1,000 rows', type: 'range-xlsx', seconds: [8, 8], metrics: [ms('firstPaintMs', 20), ms('editMedianMs', 3), ms('undoMs', 3), ...mt, ...mem] },
  { name: 'large sheet resize, merge and sheet tabs', type: 'xlsx-layout', seconds: [10, 12], metrics: [ms('resizeMedianMs', 2), ms('mergeMedianMs', 2), ms('sheetTabMedianMs', 2), ms('recoveryTakeMs', 5), bytes('recoveryBytes', 1024), ...mt, ...mem] },
  { name: 'typing in Find in a large sheet', type: 'xlsx-find', seconds: [14, 14], metrics: [ms('firstLetterMs', 15), ms('laterLetterMs', 8), ...mt, ...mem] },
  { name: 'unlock and save a workbook with a password', type: 'office-password', seconds: [12, 14], metrics: [ms('unlockMs', 25), ms('saveMs', 20), ...(mem.length ? [{ ...mem[1], key: 'unlockPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noPasswords })) },
  { name: 'sparse sheet, conditional formatting and bulk styles', type: 'xlsx-sparse-cf-styles', seconds: [10, 12], metrics: [ms('firstPaintMs', 20), ms('sparseResizeMedianMs', 2), ms('cfEditPaintMedianMs', 2), ms('bulkStyleMs', 10), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'formula workbook', type: 'formula-xlsx', seconds: [13, 13], metrics: [ms('firstPaintMs', 20), ms('switchMedianMs', 2), ms('localEditMedianMs', 2), ms('localEditP90Ms', 4, 1.35), ms('globalEditMedianMs', 6), ms('globalEditMaxMs', 12, 1.35), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'model workbook', type: 'model-xlsx', seconds: [10, 11], metrics: [ms('firstPaintMs', 20), ms('unrelatedEditMedianMs', 2), ms('inputEditMedianMs', 6), ms('dataEditMedianMs', 6), ms('saveMs', 12), ...mt, ...mem] },
  { name: 'formula-heavy workbook, opened and closed', type: 'xlsx-close', seconds: [34, 34], metrics: [ms('firstPaintMs', 20), ...(linux ? [{ key: 'closedMb', unit: 'MB', ratio: 1.12, floor: 30, subtleRatio: 1.06, subtleFloor: 20 }] : []), ...mt, ...mem] },
  { name: 'edited workbook to PDF', type: 'xlsx-pdf', seconds: [10, 11], metrics: [ms('exportMs', 20), ...mt, ...mem] },
  { name: 'resized rows to PDF', type: 'xlsx-pdf-heights', seconds: [11, 11], metrics: [ms('exportMs', 20), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: '2,000-row workbook to PDF', type: 'xlsx-pdf', file: 'print-sheet.xlsx', seconds: [13, 14], metrics: [ms('exportMs', 30), ...mt, ...mem] },
  { name: '2,000-row workbook with accents to PDF', type: 'xlsx-pdf', file: 'print-accents-sheet.xlsx', seconds: [16, 16], metrics: [ms('exportMs', 30), ...mt, ...mem] },
  { name: 'print a 2,000-row workbook', type: 'xlsx-print', file: 'print-sheet.xlsx', seconds: [10, 11], metrics: [ms('printMs', 30), ...(mem.length ? [{ ...mem[1], key: 'printPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noSheetPrint })) },
  { name: 'bank export CSV', type: 'xlsx', file: 'bank-export.csv', seconds: [9, 11], metrics: [ms('firstPaintMs', 18), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'Japanese CSV', type: 'xlsx', file: 'japanese-export.csv', seconds: [10, 11], metrics: [ms('firstPaintMs', 18), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'large CSV', type: 'xlsx', file: 'large-export.csv', seconds: [12, 16], metrics: [ms('firstPaintMs', 25), ...typing, ms('scrollMs', 20, 1.35), ms('saveMs', 15), ...mt, ...mem] },
  { name: 'edited workbook copied as Markdown', type: 'xlsx-markdown', seconds: [8, 8], metrics: [ms('copyMs', 12), ...mt, ...mem] },
  { name: 'large edited workbook copied as Markdown', type: 'xlsx-markdown', file: 'large-sheet.xlsx', seconds: [8, 9], metrics: [ms('copyMs', 20), ...mt, ...mem] },
  { name: 'cached formulas to CSV', type: 'formula-csv', seconds: [7, 6], metrics: [ms('csvMs', 20), ...mt, ...mem] },
  { name: 'edited workbook to CSV', type: 'xlsx-csv', seconds: [8, 9], metrics: [ms('csvMs', 12), ...mt, ...mem] },
  { name: 'large edited workbook to CSV', type: 'xlsx-csv', file: 'large-sheet.xlsx', seconds: [9, 9], metrics: [ms('csvMs', 20), ...mt, ...mem] },
  { name: 'huge edited workbook to CSV', type: 'xlsx-csv', file: 'huge-sheet.xlsx', seconds: [10, 11], metrics: [ms('csvMs', 20), ...mt, ...mem] },

  // Slides: normal, large, and filmstrip jumps
  { name: 'normal deck', type: 'pptx', file: 'normal-deck.pptx', seconds: [11, 17], metrics: [ms('firstPaintMs', 18), ms('switchMedianMs', 1), ms('switchP90Ms', 2, 1.35), ms('editMedianMs', 1), ms('reorderMedianMs', 2), ms('filmstripScrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'old .ppt deck', type: 'ppt', seconds: [9, 12], metrics: [ms('firstPaintMs', 20), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'report from another app (.rtf)', type: 'import', seconds: [9, 12], metrics: [ms('firstPaintMs', 20), ms('saveMs', 8), ...(mem.length ? [{ ...mem[1], key: 'importPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noImport })) },
  { name: 'deck of photos, and typing in a text box that grows', type: 'pptx-photos', seconds: [14, 19], metrics: [ms('firstPaintMs', 18), ms('picturesMs', 100), ms('medianKeyMs', 1), ms('p95KeyMs', 2, 1.35), ...mt, ...mem] },
  { name: 'going through a deck of photos, and its slideshow', type: 'pptx-photo-tour', seconds: [46, 48], metrics: [ms('editorPhotoMs', 20, 1.35), ms('showPhotoMs', 20, 1.35), ...mem] },
  { name: 'open normal deck to PDF', type: 'pptx-pdf', file: 'normal-deck.pptx', seconds: [10, 12], metrics: [ms('exportMs', 20), ...mt, ...mem] },
  { name: 'normal deck with gradients and shadows', type: 'pptx', file: 'styled-deck.pptx', seconds: [13, 20], metrics: [ms('firstPaintMs', 18), ms('switchMedianMs', 1), ms('switchP90Ms', 2, 1.35), ms('editMedianMs', 1), ms('reorderMedianMs', 2), ms('filmstripScrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'open deck with gradients and shadows to PDF', type: 'pptx-pdf', file: 'styled-deck.pptx', seconds: [10, 15], metrics: [ms('exportMs', 20), ...mt, ...mem] },
  { name: 'open deck with charts, SmartArt and pictures to PDF', type: 'pptx-pdf', file: 'mixed-deck.pptx', seconds: [11, 15], metrics: [ms('exportMs', 30), ...mt, ...mem] },
  { name: 'replace text in 1,000 slide frames', type: 'pptx-replace', seconds: [12, 21], metrics: [ms('replaceMs', 5), ms('undoMs', 5), ...mt, ...mem] },
  { name: 'large deck', type: 'pptx', seconds: [16, 23], metrics: [ms('firstPaintMs', 20), ms('switchMedianMs', 1), ms('switchP90Ms', 2, 1.35), ms('editMedianMs', 1), ms('reorderMedianMs', 2), ms('filmstripScrollMs', 20, 1.35), ms('saveMs', 8), ...mt, ...mem] },
  { name: 'edit text beside charts and SmartArt', type: 'pptx-charts', seconds: [16, 58], metrics: [ms('editMedianMs', 0.5, 1.25), ms('editP90Ms', 1, 1.35), ...mt, ...mem] },
  { name: 'animate, type and save in a deck with five animations a slide', type: 'pptx-animations', file: 'normal-deck.pptx', seconds: [10, 14], metrics: [ms('typeMs', 1), ms('saveMs', 8), ...['addMs', 'animatedTypeMs'].map((m) => ({ ...ms(m, 1), mainCannot: noAnimations })), ...['animatedSaveMs', 'playMs'].map((m) => ({ ...ms(m, 8), mainCannot: noAnimations })), ...[...mt, ...mem].map((m) => ({ ...m, mainCannot: noAnimations }))] },
  { name: 'type and save in a deck with five comments a slide', type: 'pptx-comments', file: 'normal-deck.pptx', seconds: [10, 14], metrics: [ms('typeMs', 1), { ...ms('addMs', 1), mainCannot: noComments }, ms('saveMs', 8), { ...ms('commentSaveMs', 8), mainCannot: noComments }, ...[...mt, ...mem].map((m) => ({ ...m, mainCannot: noComments }))] },
  { name: 'copy and paste ten slides', type: 'pptx-copy-slides', file: 'normal-deck.pptx', seconds: [10, 14], metrics: [ms('saveMs', 8), ...[ms('copyMs', 8), ms('pasteMs', 8), ms('pastedSaveMs', 8)].map((m) => ({ ...m, mainCannot: noCopiedSlides }))] },
  { name: 'jump to first and last slides', type: 'pptx-navigation', seconds: [11, 26], metrics: [ms('jumpMedianMs', 6), ...mem] },
  { name: 'play the slideshow', type: 'pptx-present', file: 'normal-deck.pptx', seconds: [20, 34], metrics: [ms('presentMs', 6), ms('turnMedianMs', 4), ...mem] },
  { name: 'slide history', type: 'pptx-history', seconds: [12, 10], metrics: [ms('slideStateMs', 1), ms('restoreSlideMs', 1), ...mem] },

  // PDF viewer: open, search, scroll, copy, select, zoom, highlight/save/flatten, photo cache
  // In WebKit a search races the text the viewer reads in the background, so its time varies up
  // to 5 times between runs of one build.
  { name: 'long PDF', type: 'pdf', seconds: [24, 34], metrics: [ms('firstPaintMs', 25), ms('textReadyMs', 40), ...(webkit ? [] : [ms('searchMs', 30), ms('repeatSearchMs', 15)]), { key: 'thumbnailsFirst', unit: 'calls', ratio: 1, floor: 1, subtleRatio: 1, subtleFloor: 1 }, ms('scrollMidMs', 30, 1.35), ms('scrollEndMs', 30, 1.35), ...mt, ...mem] },
  { name: 'long PDF, copying all text', type: 'pdf-copy', seconds: [13, 15], metrics: [ms('copyMs', 30), ...mem] },
  { name: 'normal PDF, selecting text', type: 'pdf-select', file: 'normal-paper.pdf', seconds: [16, 23], metrics: [ms('firstPaintMs', 20), ms('textMs', 20), ms('scrollMs', 25, 1.35), ms('selectMs', 30), ...mt, ...mem] },
  { name: 'normal tagged PDF with notes and attached files', type: 'pdf-reviewed', file: 'reviewed-paper.pdf', seconds: [14, 16], metrics: [ms('firstPaintMs', 20), ms('checkedMs', 25), ms('pickMs', 20), ...mt, ...mem] },
  { name: 'normal PDF with comments, delete one, undo and save', type: 'pdf-comment', file: 'reviewed-paper.pdf', seconds: [32, 56], metrics: [ms('deleteMs', 20), ms('undoMs', 20), ms('saveMs', 15), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: 'normal PDF with layers, duplicate a page, save and flatten', type: 'pdf-layers', file: 'layered-paper.pdf', seconds: [27, 48], metrics: [ms('firstPaintMs', 20), ms('duplicateMs', 20), ms('saveMs', 15), ms('flattenMs', 15), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: 'normal PDF, zoom to sharp text', type: 'pdf-zoom', file: 'normal-paper.pdf', seconds: [18, 14], metrics: [ms('zoomMs', 25), ...mem] },
  { name: 'long PDF, zoom to sharp text', type: 'pdf-zoom', file: 'large-document.pdf', seconds: [13, 15], metrics: [ms('zoomMs', 25), ...mem] },
  { name: 'normal PDF, highlight, save and flatten', type: 'pdf-edit', file: 'normal-paper.pdf', seconds: [20, 21], metrics: [ms('firstPaintMs', 20), ...(webkit ? [] : [ms('searchMs', 25), ms('repeatSearchMs', 15)]), ms('editMs', 20), ms('saveMs', 15), ms('exportMs', 18), ...mt, ...mem] },
  { name: 'long PDF, highlight, save and flatten', type: 'pdf-edit', file: 'large-document.pdf', seconds: [25, 25], metrics: [ms('firstPaintMs', 25), ...(webkit ? [] : [ms('searchMs', 30), ms('repeatSearchMs', 15)]), ms('editMs', 20), ms('saveMs', 15), ms('exportMs', 25), ...mt, ...mem] },
  { name: 'PDF form, fill 39 fields and save', type: 'pdf-fill', seconds: [16, 34], metrics: [ms('firstPaintMs', 20), ms('fillMs', 60), ms('saveMs', 15), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: 'normal PDF, initial every page and save', type: 'pdf-sign', file: 'normal-paper.pdf', seconds: [28, 99], metrics: [ms('saveMs', 15), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: 'PDF with fonts it doesn’t include', type: 'pdf-fonts', seconds: [8, 12], metrics: [ms('firstPaintMs', 20), ...mt, ...mem] },
  { name: 'PDF form with object streams, fill, delete a page and save', type: 'pdf-form-save', file: 'form-objects.pdf', seconds: [14, 24], metrics: [ms('saveMs', 15), bytes('outputBytes', 4096), ...mt, ...mem] },
  { name: 'scanned PDF, save a searchable copy', type: 'pdf-searchable', seconds: [12, 16], metrics: [ms('readMs', 60), ...[ms('copyMs', 25), bytes('outputBytes', 4096), ...(mem.length ? [{ ...mem[1], key: 'copyPeakMb' }] : []), ...(webkit ? [] : [ms('mainThread.copy.longTaskMaxMs', 25, 1.25)])].map((m) => ({ ...m, mainCannot: noTextCopy }))] },
  { name: 'dense PDF grid, selectable text', type: 'pdf-grid', seconds: [8, 11], metrics: [ms('textMs', 25), ...mem] },
  { name: 'JPEG album thumbnails', type: 'pdf-jpeg', seconds: [8, 9], metrics: [ms('thumbnailsMs', 25), ...mem] },
  { name: 'photo-heavy PDF scrolling', type: 'photo-pdf', seconds: [26, 46], metrics: [ms('firstPaintMs', 25), ms('scrollMedianMs', 25, 1.35), ms('scrollMaxMs', 35, 1.35), ...mt, ...mem] },
  { name: 'PDF form, filled count, next empty and recount', type: 'pdf-form', seconds: [32, 40], metrics: [ms('firstPaintMs', 25), ms('formReadyMs', 30), { key: 'formRequests', unit: 'calls', ratio: 1, floor: 0, subtleRatio: 1, subtleFloor: 0 }, ms('nextEmptyMs', 20), ms('recountMs', 15), ...mt, ...mem] },
  { name: 'normal PDF crash recovery', type: 'pdf-recovery', file: 'normal-paper.pdf', seconds: [34, 40], metrics: [ms('recoveryWorkMs', 10), bytes('recoveryBytes', 1024), ...mt, ...mem] },
  { name: 'photo-heavy PDF crash recovery', type: 'pdf-recovery', file: 'photo-document.pdf', seconds: [34, 45], metrics: [ms('recoveryWorkMs', 15), bytes('recoveryBytes', 4096), ...mt, ...mem] },

  // Cross-format exports, conversions, media decoding, image gallery, and multi-tab close cleanup
  { name: 'CJK document and searchable TIFF to PDF', type: 'pdf-text', seconds: [14, 10], metrics: [ms('cjkMs', 25), ms('scanMs', 25), ...mt, ...mem] },
  { name: 'PDF export', type: 'pdf-export', seconds: [13, 13], metrics: [ms('wordNormal.ms', 20), ms('wordRepeat.ms', 12), ms('wordImageHeavy.ms', 30), ms('slidesNormal.ms', 20), ms('slidesLarge.ms', 30), ms('imagesBatch12.ms', 20), ...mt, ...mem] },
  { name: '2,000 OCR blocks to Word', type: 'ocr-docx', seconds: [7, 6], metrics: [ms('convertMs', 20), ...mt, ...mem] },
  { name: 'dense PDF to Word', type: 'pdf-docx', seconds: [17, 14], metrics: [ms('convertMs', 40), ...mt, ...mem] },
  { name: 'normal PDF to Word', type: 'pdf-docx', file: 'normal-paper.pdf', seconds: [17, 14], metrics: [ms('convertMs', 40), ...mt, ...mem] },
  { name: 'normal PDF to Word, tables found with AI', type: 'pdf-docx-ai', file: 'normal-paper.pdf', seconds: [17, 14], metrics: [ms('modelMs', 40), ...(mem.length ? [{ ...mem[1], key: 'modelPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noTableModel })) },
  { name: 'PDF with formulas to Word', type: 'pdf-docx-math', file: 'formulas.pdf', seconds: [17, 14], metrics: [ms('modelMs', 40), ...(mem.length ? [{ ...mem[1], key: 'modelPeakMb' }] : []), ...mt].map((m) => ({ ...m, mainCannot: noMathModel })) },
  { name: 'conversion', type: 'convert', seconds: [10, 10], metrics: [ms('docxToMd.ms', 20), ms('xlsxToMd.ms', 20), ms('mdToDocx.ms', 20), ms('pdfToDocx.ms', 30), ...mt, ...mem] },
  ...[['1-bit', 'bilevel.tif'], ['8-bit grayscale', 'gray.tif'], ['RGB', 'rgb.tif']].map(([format, file]) => ({
    name: `Paste ${format} TIFF into Word`, type: 'tiff-png', file, seconds: [10, 12],
    metrics: [ms('ms', 12), bytes('outputBytes', 1024), ...mt, ...mem],
  })),
  { name: 'TIFF and metafile pictures', type: 'media-pictures', seconds: [14, 31], metrics: [ms('docxPicturesMs', 25), ms('pptxPicturesMs', 25), ...mt, ...mem] },
  { name: 'image set gallery', type: 'image-set', seconds: [15, 33], metrics: [ms('firstPaintMs', 20), ms('allThumbsMs', 30), ms('switchMedianMs', 15, 1.35), ms('closeMs', 20), ...mt, ...mem] },
  { name: 'multi-tab switch and close memory', type: 'tab-lifecycle', seconds: [18, 34], metrics: [ms('openAllMs', 35), ms('switchMedianMs', 15, 1.35), ms('closeAllMs', 25), ...mt, ...mem] },
]

if (!listShardsArg && dirs.length !== 2) throw new Error('Usage: node scripts/perf-compare.mjs [--webkit] [--shard=k/n] <main dist> <this dist>')
for (const d of dirs) if (!existsSync(`${d}/index.html`)) throw new Error(`Missing build: ${d}/index.html`)

/** The most jobs CI splits the comparison into, when every scenario may have changed. */
const MOST_JOBS = webkit ? 14 : 10
const changed = dirs.length === 2 && !compareAll ? likelyChanged(...dirs) : () => true
const seconds = (s) => cost(s.seconds[webkit ? 1 : 0], changed(s.type))

/** Packs scenarios into `total` shards of about the same length: longest first, each into the shortest shard so far. */
function partitionScenarios(scenarios, total) {
  const buckets = Array.from({ length: total }, () => ({ seconds: 0, items: [] }))
  const ranked = scenarios.map((s, idx) => ({ s, idx })).sort((a, b) => seconds(b.s) - seconds(a.s) || a.idx - b.idx)
  for (const entry of ranked) {
    const best = buckets.reduce((a, b) => (b.seconds < a.seconds ? b : a))
    best.seconds += seconds(entry.s)
    best.items.push(entry)
  }
  return buckets.map((b) => b.items.sort((a, b) => a.idx - b.idx).map((e) => e.s))
}

if (listShardsArg) {
  const n = Number(listShardsArg)
  if (!Number.isInteger(n) || n < 1) throw new Error(`Invalid --list-shards=${listShardsArg}`)
  const parts = partitionScenarios(ALL_SCENARIOS, n)
  for (const [i, items] of parts.entries()) {
    const w = items.reduce((a, s) => a + seconds(s), 0)
    console.log(`Shard ${i + 1}/${n} (${items.length} scenarios, ${Math.round(w)} s): ${items.map((s) => s.name).join(', ')}`)
  }
  process.exit(0)
}

if (args.includes('--jobs')) {
  const jobs = jobsFor(ALL_SCENARIOS.reduce((sum, s) => sum + seconds(s), 0), MOST_JOBS)
  console.log(JSON.stringify(Array.from({ length: jobs }, (_, i) => i + 1)))
  process.exit(0)
}

const SCENARIOS = shard ? partitionScenarios(ALL_SCENARIOS, shard.total)[shard.index - 1] : ALL_SCENARIOS
if (!SCENARIOS.length) throw new Error(`Shard ${shard.index}/${shard.total} has no scenarios`)

const children = new Set()
// Every process seen under a child, so the browser can be stopped even after the child exits.
const seen = new Map()
const watch = (child) => process.platform !== 'win32' && descendants(child.pid).forEach((pid) => seen.get(child)?.add(pid))
// Each benchmark gets its own value of this variable, which its browser inherits, so the browser
// is found even when the benchmark died before anything saw it.
const TAG = 'WRITAN_PERF_RUN'
let tags = 0
// Runs whose processes were still there after cleanup. They could slow the runs after them.
const outlived = []
const kill = (pids) => {
  for (const pid of pids) {
    try {
      process.kill(pid, 'SIGKILL')
    } catch {}
  }
}
/** Stops a child and every process seen under it or carrying its tag. */
function stop(child) {
  watch(child)
  // Benchmarks run in their own process group, which also holds processes they orphaned. The
  // browser makes its own group, so its processes are stopped by pid.
  kill([...(child.group ? [-child.pid] : []), child.pid, ...(seen.get(child) ?? [])])
  seen.delete(child)
  // Then by tag, until two scans 50 ms apart find none, since a browser may have started while
  // the rest stopped.
  if (!child.tag || process.platform === 'win32') return
  let empty = 0
  for (let i = 0; i < 10 && empty < 2; i++) {
    const tagged = withEnv(TAG, child.tag)
    empty = tagged.length ? 0 : empty + 1
    kill(tagged)
    if (empty === 2) break
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50)
  }
  if (empty < 2) outlived.push(child.tag)
}
const stopAll = () => children.forEach(stop)
for (const sig of ['SIGINT', 'SIGTERM']) {
  process.on(sig, () => {
    stopAll()
    process.exit(128 + (sig === 'SIGINT' ? 2 : 15))
  })
}

/** Serves one build with Vite's preview server, once that server says it is listening. */
async function serve(dir, port) {
  const server = spawn(process.execPath, ['scripts/perf-serve.mjs', resolve(dir), String(port)], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
  })
  const asked = new Set()
  server.on('message', ({ path }) => asked.add(path))
  children.add(server)
  seen.set(server, new Set())
  let log = ''
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`Vite preview for ${dir} did not start\n${log}`)), 30_000)
    server.stdout.on('data', (chunk) => {
      log += chunk
      // Vite colors its output on CI, which splits the words with escape codes.
      if (/Local:/.test(log.replace(/\x1b\[[0-9;]*m/g, ''))) {
        clearTimeout(timer)
        resolve()
      }
    })
    server.stderr.on('data', (chunk) => (log += chunk))
    server.once('exit', (code) => {
      clearTimeout(timer)
      reject(new Error(`Vite preview for ${dir} exited (${code}); is port ${port} in use?\n${log}`))
    })
  })
  return { url: `http://${HOST}:${port}/`, asked }
}

/** Runs one scenario against one server: its JSON with the peak renderer memory added, or a problem. */
async function bench({ url, asked }, scenario, isHead) {
  asked.clear()
  const tag = `${process.pid}-${++tags}`
  const env = { ...process.env, WRITAN_URL: url, ENGINE: webkit ? 'webkit' : 'chromium', PERF_RETAINED: '1', [TAG]: tag }
  delete env.WRITAN_BROWSER_CDP
  if (!isHead || webkit) for (const k of Object.keys(env)) if (k.startsWith('PERF_BUDGET_')) delete env[k]
  const args = ['tests/stress/perf/bench.mjs', `--type=${scenario.type}`]
  if (scenario.file) args.push(fixtures + scenario.file)
  const child = spawn(process.execPath, args, { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'], detached: process.platform !== 'win32' })
  child.group = process.platform !== 'win32'
  child.tag = tag
  children.add(child)
  seen.set(child, new Set())
  let out = ''
  let err = ''
  child.stdout.on('data', (c) => (out += c))
  child.stderr.on('data', (c) => (err += c))
  let peakMb = 0
  const sampler = mem.length
    ? setInterval(() => {
        watch(child)
        peakMb = Math.max(peakMb, pageMemoryMb(child.pid))
      }, 50)
    : null
  // 'close' waits for the pipes too, so the output is complete. A process left holding the pipes
  // can delay it forever, so the deadline doesn't wait for it.
  let timer
  const deadline = new Promise((resolve) => (timer = setTimeout(() => resolve(null), RUN_TIMEOUT_MS)))
  const closed = await Promise.race([once(child, 'close'), deadline])
  clearTimeout(timer)
  clearInterval(sampler)
  stop(child)
  children.delete(child)
  if (!closed) {
    child.stdout.destroy()
    child.stderr.destroy()
    return { problem: `timed out after ${RUN_TIMEOUT_MS / 1000} s` }
  }
  const [code, signal] = closed
  const tail = () => (out + err).trim().split('\n').slice(-15).join('\n')
  if (code !== 0 || signal) {
    let failures = null
    try {
      failures = JSON.parse(out.slice(out.indexOf('{'), out.lastIndexOf('}') + 1)).failures
    } catch {}
    return { problem: failures?.length ? failures.join('; ') : `${signal ?? `exit ${code}`}: ${tail()}` }
  }
  try {
    const json = JSON.parse(out.slice(out.indexOf('{'), out.lastIndexOf('}') + 1))
    if (peakMb) json.peakMb = peakMb
    const retained = Number(/^retainedMb=(\d+)$/m.exec(err)?.[1])
    if (retained) json.retainedMb = retained
    return { json }
  } catch {
    return { problem: `no JSON: ${tail()}` }
  }
}

process.on('exit', stopAll)
try {
  const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
  if (generated.status !== 0) throw new Error(`Generating the corpus failed (${generated.signal ?? `exit ${generated.status}`})`)
  const basePort = Number(process.env.PERF_PORT_BASE) || 4181
  const mainServer = await serve(dirs[0], basePort)
  const headServer = await serve(dirs[1], basePort + 1)
  const same = sameCode(resolve(dirs[0]), resolve(dirs[1]))
  const results = SCENARIOS.map((s) => ({ ...s, pairs: [], problems: [], baseProblems: [], runs: 0, retries: 0, replaced: 0, recovered: false, unchanged: false }))
  // One unmeasured start on each build, so the first scenario doesn't pay for cold caches. In
  // WebKit a failure of this build there counts against the first scenario's one allowed failure.
  const warmUp = []
  for (const server of [mainServer, headServer]) {
    const { problem } = await bench(server, SCENARIOS[0], false)
    if (problem && webkit && server === headServer) results[0].problems.push(`warm-up: ${problem}`)
    // Main's failures elsewhere are tried again, so this one only goes in the report.
    else if (problem && webkit) warmUp.push(`main's build failed its warm-up: ${problem}`)
  }

  const pair = async (r) => {
    // A replacement keeps the order of the pair it replaces.
    const headFirst = (r.runs - r.replaced) % 2 === 0
    r.runs++
    const got = {}
    for (const isHead of headFirst ? [true, false] : [false, true]) {
      const { json, problem } = await bench(isHead ? headServer : mainServer, r, isHead)
      if (problem) (isHead ? r.problems : r.baseProblems).push(problem)
      else if (isHead && r.problems.length) r.recovered = true
      got[isHead ? 'head' : 'base'] = json
      if (isHead && json && r.runs === 1 && !compareAll && headServer.asked.size && [...headServer.asked].every(same)) {
        r.unchanged = true
        return true
      }
    }
    if (got.base && got.head) r.pairs.push([got.base, got.head])
    return !!(got.base && got.head)
  }
  // WebKit now and then stops a page that runs on both builds, with a crash or an engine error.
  // So there a pair this build failed is replaced by a new pair, once per scenario, and a second
  // failure fails the check. Elsewhere this is one pair.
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
    if (r.unchanged) return
    if (r.pairs.length === done && r.problems.length <= allowed && r.retries < 2) {
      r.retries++
      await attempt(r)
    }
  }
  for (const r of results) {
    console.log(`Measuring ${r.name}`)
    for (let i = 0; i < FIRST_PAIRS && !r.unchanged; i++) await measure(r)
    if (r.unchanged) console.log('Not compared: it ran only code that main has too')
  }
  for (const r of results.filter((r) => !r.unchanged && r.problems.length <= allowed && compare(r).some((m) => m.suspect))) {
    console.log(`Measuring ${r.name} up to ${MORE_PAIRS} more times`)
    let left = MORE_PAIRS
    while (left && !settled(r, left)) {
      await measure(r)
      left--
    }
    if (left) console.log(`Stopped ${left} pairs early: no metric can still fail`)
  }

  const fmt = (v, unit) => (v === null ? 'n/a' : unit === 'calls' ? String(v) : unit === 'B' ? `${Math.round(v / 1024)} KB` : unit === 'MB' ? `${Math.round(v)} MB` : `${Math.round(v * 10) / 10} ms`)
  const shardLabel = shard ? ` (shard ${shard.index}/${shard.total})` : ''
  const lines = [`## Performance against main, ${engine} on ${os}${shardLabel}`, '', '| Scenario | Metric | main | this PR | Change | Pairs worse |', '| --- | --- | ---: | ---: | --- | ---: |']
  const regressions = []
  const failures = []
  const failedOnce = []
  for (const r of results.filter((r) => !r.unchanged)) {
    if (r.problems.length > allowed) failures.push(`${r.name}: ${r.problems.join(' Then: ')}`)
    else if (r.problems.length && !r.recovered) failures.push(`${r.name}: no later run of this build finished: ${r.problems[0]}`)
    else if (r.problems.length) failedOnce.push(`${r.name}: ${r.problems[0]}`)
    // Main's build couldn't run it. If this pull request adds the scenario, the maintainer can
    // merge past this.
    if (!r.pairs.length) failures.push(r.problems.length ? `${r.name}: no pair finished on both builds${r.baseProblems.length ? `. main: ${r.baseProblems[0]}` : ''}` : `${r.name}: main's build failed every run: ${r.baseProblems[0]}`)
    for (const m of compare(r)) {
      if (r.pairs.length && m.missing) failures.push(`${r.name}: ${m.key} is missing from too many runs`)
      const signed = (v, text) => `${v > 0 ? '+' : ''}${text}`
      const pct = m.change !== null ? signed(m.change, `${Math.round(m.change * 100)}%`) : m.diff !== null ? signed(m.diff, fmt(m.diff, m.unit)) : null
      const change = m.subtleWorse ? `**${pct}, consistent slowdown**` : m.worse ? `**${pct}, worse**` : m.better ? `${pct}, better` : m.isNew ? 'new, main can’t do it yet' : pct === null ? '' : `${pct}, within noise`
      if (m.worse) regressions.push(`${r.name} ${m.key}: ${fmt(m.base, m.unit)} on main, ${fmt(m.head, m.unit)} here${m.subtleWorse ? ' (consistent across pairs)' : ''}`)
      const attempts = r.runs - r.replaced
      const count = m.subtleWorse ? `${m.subtleWorsePairs} of ${attempts} (subtle)` : `${m.worsePairs} of ${attempts}`
      lines.push(`| ${r.name} | ${m.key} | ${fmt(m.base, m.unit)} | ${fmt(m.head, m.unit)} | ${change} | ${count} |`)
    }
  }
  lines.push('', 'Change is the median change across pairs.' + (mem.length ? ' retainedMb is what the page’s renderer processes hold after full collections at the end. peakMb is their peak, sampled every 50 ms.' : ''), '')
  // Deterministic WASM bundle-size and max-single-function check (once per Chromium comparison).
  if (!webkit && (!shard || shard.index === 1)) {
    const wasm = compareWasmBuilds(dirs[0], dirs[1])
    lines.push(wasm.report)
    regressions.push(...wasm.regressions)
  }
  const unchanged = results.filter((r) => r.unchanged)
  if (unchanged.length) lines.push(`${unchanged.length} of ${results.length} scenarios ran only code that main has too, so they ran once and weren’t compared: ${unchanged.map((r) => r.name).join(', ')}.`, '')
  if (outlived.length) failures.push(`processes of ${outlived.length} runs were still there after cleanup`)
  if (warmUp.length) lines.push(...warmUp.map((w) => w.replace(/\n/g, ' ')), '')
  if (failures.length) lines.push('Measurement failed:', '', ...failures.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (failedOnce.length) lines.push('Failed once on this build, then ran:', '', ...failedOnce.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (regressions.length) lines.push('Worse than main:', '', ...regressions.map((r) => `- ${r}`), '')
  else if (!failures.length) lines.push('Nothing measured is worse than main.')
  const report = lines.join('\n') + '\n'
  console.log(report)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
  process.exitCode = failures.length || regressions.length ? 1 : 0
} finally {
  stopAll()
}
