// Builds the document and PDF engines for WebAssembly: one module for each Office format's editor
// (Word, PowerPoint, Excel and CSV), so opening a document loads only its own format's code, one
// for the conversion worker, which reads and writes them all, and the PDF, legacy PowerPoint and
// password modules. Each loads on demand. The wasm-bindgen CLI version must match the pin in
// crates/Cargo.toml.
//
// Word's and Excel's modules are each in two files: drawing that only some documents need is in
// office_word_on_demand.wasm and office_sheets_on_demand.wasm, which load when such a document opens
// (src/engine/onDemand.ts, crates/office-word/src/view/on_demand.rs and office-sheets').
//
// Pass --fast (or WRITAN_WASM_PROFILE=wasm-fast) to use the `wasm-fast` profile for local dev and
// non-perf CI checks. Production builds default to full fat-LTO `release`.
//
// With --web, also builds crates/collab-wasm, the iroh client the web build joins shared documents
// with (docs/internals/web.md). Its crypto library has C code, so that needs a C compiler that
// targets WebAssembly: clang on Linux, or Homebrew's llvm on a Mac
// (CC_wasm32_unknown_unknown=$(brew --prefix llvm)/bin/clang).
//
// A module any checkout on this computer has built from the same code is copied instead
// (scripts/engine-cache.mjs), except with --force.
//
// --part=office or --part=word builds about half of the modules, so CI can build both halves at once
// on two machines (.github/workflows/ci.yml).

import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { cacheFolder, keep, moduleKey, restore, toolsKey } from './engine-cache.mjs'
import { EDITORS, engineId } from './engine-id.mjs'
import { addAsyncReset, findExecutable, splitModule } from './wasm-tools.mjs'

const script = fileURLToPath(import.meta.url)
const part = process.argv.find((a) => a.startsWith('--part='))?.slice(7)
if (part !== undefined && part !== 'office' && part !== 'word') throw new Error(`Unknown --part=${part}. Expected "office" or "word".`)
const root = join(dirname(script), '..')
const crates = join(root, 'crates')
const env = { ...process.env, CARGO_TARGET_DIR: resolve(crates, process.env.CARGO_TARGET_DIR ?? 'target') }
const force = process.argv.includes('--force')
// A base engine restored by CI shares the binding toolchain but not the sources. Always run
// Cargo for every module; only reuse the post-processing of byte-identical Cargo outputs.
const recheck = !force && process.env.WRITAN_RECHECK_WASM === '1'

function resolveProfile() {
  if (process.argv.includes('--fast')) return 'wasm-fast'
  const requested = process.env.WRITAN_WASM_PROFILE?.trim()
  if (!requested || requested === 'release') return 'release'
  if (requested === 'fast' || requested === 'wasm-fast') return 'wasm-fast'
  throw new Error(`Unknown WRITAN_WASM_PROFILE "${requested}". Expected "release" or "wasm-fast".`)
}

function simdOverrideState(flags) {
  let last = null
  for (const m of flags.matchAll(/([+-])simd128\b/g)) last = m[1]
  return last
}

const profile = resolveProfile()
const cargoProfileArgs = profile === 'release' ? ['--release'] : ['--profile', profile]
const rustflagsOverride = env.CARGO_ENCODED_RUSTFLAGS || env.RUSTFLAGS || ''
const simdEnabled =
  process.env.WRITAN_WASM_SIMD !== '0' && (!rustflagsOverride || simdOverrideState(rustflagsOverride) === '+')
const wasmOptPath = profile === 'release' ? findExecutable('wasm-opt', env) : null
const wasmSplitPath = wasmOptPath ? findExecutable('wasm-split', env) : null
const requireWasmOpt = profile === 'release' && process.env.WRITAN_REQUIRE_WASM_OPT === '1'
const wasmFeatures = [
  '--enable-simd',
  '--enable-bulk-memory',
  '--enable-nontrapping-float-to-int',
  '--enable-sign-ext',
  '--enable-mutable-globals',
  '--enable-reference-types',
  '--enable-multivalue',
]
const wasmOptFlags = ['-O3', ...wasmFeatures, '--strip-producers']
let warnedMissingWasmOpt = false
const sharedOffice = Math.max(...[script, join(dirname(script), 'wasm-tools.mjs'), join(crates, 'Cargo.toml'), join(crates, 'Cargo.lock')].map(path => statSync(path).mtimeMs))
const scriptMtime = statSync(script).mtimeMs

// Modules other checkouts built. Null when they aren't used, or a tool can't say its version.
const cache = recheck || part ? null : cacheFolder()
const tools = cache && toolsKey(crates, [
  [env.RUSTC || 'rustc', '-vV'],
  ['wasm-bindgen', '--version'],
  ...['wasm-opt', 'wasm-split'].map((name) => findExecutable(name, env)).filter(Boolean).map((path) => [path, '--version']),
], env)
const scripts = tools && [script, join(dirname(script), 'wasm-tools.mjs')].map(sha256File)

// Built on their own, Word's and Excel's modules compile office-slides at opt-level="z": what they
// draw with it is mostly drawn once, so compiling it takes the browser longer than running it.
// PowerPoint's module keeps the release default so slide rendering stays quick.
const cargoArgsFor = (job, builtProfile = profile) =>
  (job.pkg === 'office-word-wasm' || job.pkg === 'office-sheets-wasm') && builtProfile === 'release'
    ? ['--config', 'profile.release.package.office-slides.opt-level="z"']
    : []

function keyFor(job, builtProfile = profile) {
  return moduleKey(crates, job.pkg, { tools, scripts, profile: builtProfile, simd: job.simd, flags: job.flags, cargoArgs: cargoArgsFor(job, builtProfile) })
}

/** The jobs that still have to be built, once those another checkout has built are copied. */
function notKept(jobs) {
  if (!tools || force) return jobs
  // A release build will do for a fast one too.
  const profiles = [...new Set([profile, 'release'])]
  return jobs.filter((job) => {
    const found = profiles.find((p) => restore(cache, keyFor(job, p), job, (stamp) => stampMatches(job, stamp) && job.requiredFiles.every((file) => stamp.outputs[file])))
    if (found) console.log(`Copied ${job.pkg} (${found}), built before from the same code, into ${job.output}`)
    return !found
  })
}

function wasmEnvFor(job) {
  const next = { ...env, CARGO_TARGET_DIR: job.target }
  if (job.simd && !rustflagsOverride) {
    const existing = next.CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS ?? ''
    if (simdOverrideState(existing) !== '+') {
      next.CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS = `${existing} -C target-feature=+simd128`.trim()
    }
  }
  return next
}

function sha256File(filePath) {
  return createHash('sha256').update(readFileSync(filePath)).digest('hex')
}

function newest(path) {
  const info = statSync(path)
  if (!info.isDirectory()) return info.mtimeMs
  return Math.max(info.mtimeMs, ...readdirSync(path).filter(name => name !== 'target' && !name.startsWith('.'))
    .map(name => newest(join(path, name))))
}

function readStamp(stampPath) {
  if (!existsSync(stampPath)) return null
  try {
    const data = JSON.parse(readFileSync(stampPath, 'utf8'))
    if (typeof data?.profile !== 'string' || typeof data?.rawWasmSha256 !== 'string' || !data?.outputs || typeof data.outputs !== 'object') {
      return null
    }
    return data
  } catch {
    return null
  }
}

function profileSatisfied(builtProfile) {
  // A release build satisfies both release and wasm-fast; a wasm-fast build never satisfies release.
  if (profile === 'release') return builtProfile === 'release'
  return builtProfile === 'wasm-fast' || builtProfile === 'release'
}

function makeJob(
  pkg,
  output,
  sources,
  flags = [],
  { cwd = crates, target = env.CARGO_TARGET_DIR, shared = sharedOffice, simd = simdEnabled, optimize = true, split = null } = {},
) {
  const name = pkg.replaceAll('-', '_')
  const out = join(root, output)
  const requiredFiles = [name + '_bg.wasm', name + '.js', name + '.d.ts', ...(split ? [split.output] : [])]
  const stampPath = join(out, `${name}.stamp.json`)
  return { pkg, name, output, out, requiredFiles, stampPath, sources, flags, cwd, target, shared, simd, optimize, split }
}

function stampMatches(job, stamp) {
  if (!stamp || !profileSatisfied(stamp.profile)) return false
  if (Boolean(stamp.simd) !== job.simd) return false
  if (job.optimize && profile === 'release' && (wasmOptPath || requireWasmOpt) && stamp.wasmOpt !== true) return false
  if (job.split && profile === 'release' && (wasmSplitPath || requireWasmOpt) && stamp.split !== true) return false
  return true
}

function isFresh(job) {
  if (force || recheck) return false
  const stamp = readStamp(job.stampPath)
  if (!stampMatches(job, stamp)) return false
  const changed = Math.max(job.shared, ...job.sources.map(source => newest(join(crates, source))))
  return outputsMatch(job, stamp, changed)
}

function outputsMatch(job, stamp, changed) {
  for (const file of job.requiredFiles) {
    const full = join(job.out, file)
    if (!existsSync(full) || statSync(full).mtimeMs < changed) return false
    if (!stamp.outputs[file]) return false
  }
  for (const [file, expectedHash] of Object.entries(stamp.outputs)) {
    const full = join(job.out, file)
    if (!existsSync(full) || sha256File(full) !== expectedHash) return false
  }
  return true
}

const run = (cmd, args, opts) =>
  new Promise((resolve, reject) => {
    const child =
      process.platform === 'win32' && /\.(cmd|bat)$/i.test(cmd)
        ? spawn(
            process.env.ComSpec ?? 'cmd.exe',
            ['/d', '/s', '/c', `"${[cmd, ...args].map((a) => `"${String(a).replaceAll('"', '""')}"`).join(' ')}"`],
            { stdio: 'inherit', windowsVerbatimArguments: true, ...opts },
          )
        : spawn(cmd, args, { stdio: 'inherit', ...opts })
    child.on('error', reject)
    // A child killed by a signal exits with no code: that's a failure too.
    child.on('exit', (code, signal) => (code === 0 ? resolve() : reject(new Error(`${cmd} ${args.join(' ')} ${signal ? `was killed by ${signal}` : `exited with ${code}`}`))))
  })

async function bindModule(job, rawWasm, rawWasmSha256) {
  mkdirSync(job.out, { recursive: true })
  const stageDir = join(job.out, `.staging-${job.name}-${process.pid}-${Date.now()}`)
  mkdirSync(stageDir, { recursive: true })
  try {
    // Keep rarely run functions out of the ones every file runs, so the first open or save
    // of a plain file doesn't compile them as part of their caller: chart::save out of a
    // deck's write_frame (it holds the embedded Excel reader and writer), charts, WordArt,
    // tables and objects out of what draws every frame, and xlsx's fast_row (rows the byte
    // scanner can't read) out of read_rows, and the formula engine out of what opens every
    // document to convert it. In Word, each kind of chart stays out of chart::draw,
    // which is 14 KB without them and 86 KB with. Enter, Find, the format painter, alt text, bold and
    // the like stay out of Word's `command`, which runs on every key: the browser
    // optimizes that as a whole once it's busy, and its size decides how much memory that takes. The
    // painter and alt text stay out of PowerPoint's and Excel's for the same reason, and so do
    // Excel's page setup, hiding and grouping. Binaryen needs the names to match these before -O3,
    // then strips them with --strip-debug.
    // The functions most formulas use stay apart from the others, so a browser optimizes them sooner.
    const worksheetFunctions = ['call', 'text', 'other', 'sumif', 'lookup', 'finance'].map((name) => `*::eval::${name}_function*`)
    const rare = ['View>::copy_format*', 'View>::paint_format*', 'View>::set_alt_text*'].map((name) => `*${name}`)
    // The steps of PDF to Word, which would all end up in one function of 176 KB. Optimizing that took
    // the browser up to 50 MB more, at the point where writing the document takes the most memory already.
    const pdfToWord = ['*::pdf_docx::*']
    const noInline = {
      'office-word-wasm': [
        ...rare,
        '*::view::chart::*',
        '*::parse_cmd*',
        '*::WordDoc>::cmd_*',
        '*::WordView>::enter*',
        '*::WordView>::find*',
        '*::WordView>::toggle*',
        '*::WordView>::click*',
        '*::WordView>::drag*',
        '*::WordView>::place_drawing*',
        '*::WordView>::turn_drawing*',
        '*::WordView>::paste*',
        '*::WordView>::cut*',
        '*::WordView>::copy*',
        '*::WordView>::insert_table*',
        '*::WordView>::table_op*',
        '*::WordView>::crop_*',
        '*::WordView>::insert_paragraphs*',
        '*::WordView>::delete_blocks*',
        '*::WordView>::replace*',
        '*::WordView>::insert_note*',
        '*::WordView>::edit_header_footer*',
        '*::WordView>::set_link*',
        '*::WordView>::set_marks*',
        '*::WordView>::patch_marks*',
      ],
      'office-slides-wasm': [
        ...rare,
        '*::pptx::chart::save*',
        '*::view::chart::draw*',
        '*::view::chart::by_part*',
        '*SlidesView>::parts_of*',
        '*SlidesView>::chart_parts*',
        '*::view::wordart::draw*',
        '*::view::draw::Drawer>::table*',
        '*::view::draw::Drawer>::raw*',
        '*SlidesView>::comment*',
        '*::comments::follow_cells*',
        '*SlidesView>::animat*',
        '*::timing::*',
        '*SlidesView>::insert_chart*',
        '*::pptx::chart_table::*',
        '*::pptx::comments::*',
        '*SlidesView>::set_footers*',
        '*SlidesView>::find*',
        '*SlidesView>::replace*',
        '*SlidesView>::set_columns*',
        '*SlidesView>::group*',
        '*SlidesView>::ungroup*',
        '*SlidesView>::paste_frames*',
        '*SlidesView>::paste_into*',
        '*SlidesView>::duplicate_slides*',
        '*SlidesView>::delete_slides*',
        '*SlidesView>::insert_table*',
        '*SlidesView>::table_op*',
        '*SlidesView>::add_section*',
        '*SlidesView>::text_style*',
        '*SlidesView>::set_transition*',
        '*SlidesView>::apply_layout*',
        '*SlidesView>::move_slide*',
        '*SlidesView>::duplicate_frames*',
        '*SlidesView>::crop_picture*',
        '*SlidesView>::align_frames*',
        '*SlidesView>::distribute*',
        '*SlidesView>::insert_shape*',
        '*SlidesView>::toggle_bullets*',
        '*office_slides_wasm*::command::read*',
        '*SlidesDoc>::dispatch_other*',
      ],
      'office-sheets-wasm': [
        ...rare,
        'office_sheets_wasm*::run_*_cmd*',
        '*::pivot::ask::answer_*',
        '*::shape_edit::answer*',
        '*::slicers::ask::answer*',
        '*::xlsx::write::write_sheet*',
        '*::xlsx::chart::write_charts*',
        '*SheetsView>::comment*',
        '*SheetsView>::set_link*',
        '*SheetsView>::link_typed*',
        '*SheetsView>::carr*',
        '*View>::set_page_setup*',
        '*View>::hide_lines*',
        '*View>::group_lines*',
        '*View>::fold_group*',
        '*View>::show_levels*',
        '*View>::outline_steps*',
        '*View>::clear_outline*',
        '*View>::set_summary*',
        '*SheetsView>::set_runs*',
        '*SheetsView>::protect*',
        '*SheetsView>::sort*',
        '*SheetsView>::toggle_filter*',
        '*SheetsView>::set_filter*',
        '*SheetsView>::set_conditional*',
        '*SheetsView>::set_validation*',
        '*SheetsView>::add_chart*',
        '*SheetsView>::set_chart*',
        '*SheetsView>::autofill*',
        '*SheetsView>::find_again*',
        '*SheetsView>::replace*',
        '*SheetsView>::create_table*',
        '*SheetsView>::rename_sheet*',
        '*SheetsView>::delete_sheet*',
        '*SheetsView>::fit_width*',
        '*SheetsView>::set_encoding*',
        '*SheetsView>::paste_clipboard*',
        '*::xlsx::read::fast_row*',
        '*::eval::conditional_aggregate*',
        '*::functions::call*',
        ...worksheetFunctions,
      ],
      'office-convert-wasm': ['*::xlsx::read::fast_row*', '*::convert::recalculate_missing_formulas*', ...worksheetFunctions, ...pdfToWord],
    }[job.pkg] ?? []
    // The split goes by names too, and by calls to the functions it splits at.
    const splits = job.split && profile === 'release' && wasmSplitPath
    if (job.split && requireWasmOpt && !wasmSplitPath) throw new Error('wasm-split is required (WRITAN_REQUIRE_WASM_OPT=1) but was not found on PATH.')
    if (job.split && wasmOptPath && !splits) console.warn(`wasm-split not found on PATH beside wasm-opt; all of ${job.pkg} loads at once, so its size isn't a release's.`)
    if (splits) noInline.push(`${job.split.entries.replace('::', '*::')}*`)
    const inlining = job.optimize && profile === 'release' && wasmOptPath ? noInline.map((name) => `--no-inline=${name}`) : []
    const strip = inlining.length ? [] : ['--remove-name-section']
    await run('wasm-bindgen', ['--target', 'web', ...strip, ...job.flags, '--out-dir', stageDir, rawWasm])
    if (job.flags.includes('--experimental-reset-state-function')) {
      const jsPath = join(stageDir, `${job.name}.js`)
      const dtsPath = join(stageDir, `${job.name}.d.ts`)
      const patched = addAsyncReset(readFileSync(jsPath, 'utf8'), readFileSync(dtsPath, 'utf8'))
      writeFileSync(jsPath, patched.js)
      writeFileSync(dtsPath, patched.dts)
    }
    let didWasmOpt = false
    if (job.optimize && profile === 'release') {
      if (wasmOptPath) {
        const bgWasm = join(stageDir, `${job.name}_bg.wasm`)
        const optWasm = `${bgWasm}.opt`
        // Fold functions that differ only in a constant across every editor module to shrink WASM
        // download size and browser JIT memory.
        const smaller = EDITORS.includes(job.pkg) ? ['--merge-similar-functions'] : []
        await run(wasmOptPath, [...inlining, ...wasmOptFlags, ...smaller, splits ? '-g' : '--strip-debug', bgWasm, '-o', optWasm])
        renameSync(optWasm, bgWasm)
        didWasmOpt = true
      } else if (requireWasmOpt) {
        throw new Error('wasm-opt is required (WRITAN_REQUIRE_WASM_OPT=1) but was not found on PATH.')
      } else if (!warnedMissingWasmOpt) {
        warnedMissingWasmOpt = true
        console.warn('wasm-opt not found on PATH; skipping Binaryen post-optimization for release WASM.')
      }
    }
    if (job.split) {
      splitModule({
        first: join(stageDir, `${job.name}_bg.wasm`),
        second: join(stageDir, job.split.output),
        split: job.split,
        tools: splits ? { opt: wasmOptPath, split: wasmSplitPath } : null,
        features: wasmFeatures,
      })
    }
    const generatedFiles = readdirSync(stageDir).filter(f => !f.startsWith('.')).sort()
    const outputs = {}
    for (const file of generatedFiles) {
      outputs[file] = sha256File(join(stageDir, file))
    }
    // Remove previous stamp before replacing live files so an interrupted update can never
    // appear valid under a stale profile or digest.
    rmSync(job.stampPath, { force: true })
    for (const file of generatedFiles) {
      renameSync(join(stageDir, file), join(job.out, file))
    }
    const stampTmp = `${job.stampPath}.tmp-${process.pid}`
    writeFileSync(stampTmp, JSON.stringify({ profile, simd: job.simd, wasmOpt: didWasmOpt, ...(job.split ? { split: !!splits } : {}), rawWasmSha256, outputs }, null, 2) + '\n')
    renameSync(stampTmp, job.stampPath)
    const tags = [profile, ...(job.simd ? ['simd128'] : []), ...(didWasmOpt ? ['wasm-opt'] : []), ...(splits ? ['split'] : [])].join(', ')
    console.log(`Built ${job.pkg} (${tags}) into ${job.output}`)
  } finally {
    rmSync(stageDir, { recursive: true, force: true })
  }
}

/**
 * Builds stale packages for a workspace. Passes `workspaceJobs` to Cargo so shared dependencies
 * always resolve one unified feature graph, then runs wasm-bindgen for every module that was
 * marked stale or whose compiled raw `.wasm` digest changed (e.g. via Cargo feature unification).
 */
async function build(staleJobs, workspaceJobs = staleJobs) {
  if (!staleJobs.length) return
  const { cwd, target } = workspaceJobs[0]
  const keys = new Map(tools && cwd === crates ? workspaceJobs.map((job) => [job, keyFor(job)]) : [])
  await run(
    'cargo',
    ['build', ...cargoProfileArgs, ...cargoArgsFor(workspaceJobs[0]), '--target', 'wasm32-unknown-unknown', ...workspaceJobs.flatMap(j => ['-p', j.pkg])],
    { cwd, env: wasmEnvFor(workspaceJobs[0]) },
  )
  const staleSet = new Set(staleJobs.map(j => j.pkg))
  const toBind = []
  for (const job of workspaceJobs) {
    const rawWasm = join(target, 'wasm32-unknown-unknown', profile, job.name + '.wasm')
    const rawWasmSha256 = sha256File(rawWasm)
    const stamp = readStamp(job.stampPath)
    if (!stampMatches(job, stamp) || stamp.rawWasmSha256 !== rawWasmSha256 ||
        (staleSet.has(job.pkg) && (!recheck || !outputsMatch(job, stamp, 0)))) {
      toBind.push({ job, rawWasm, rawWasmSha256 })
    }
  }
  await Promise.all(toBind.map(({ job, rawWasm, rawWasmSha256 }) => bindModule(job, rawWasm, rawWasmSha256)))
  // Not if its code was edited while it was being built: it may have some of either.
  for (const { job } of toBind) if (keys.has(job) && keys.get(job) === keyFor(job)) keep(cache, keys.get(job), job)
}

// What each Office module is made of: the shared crates, and its format's. office-word draws
// SmartArt diagrams with office-slides' code, so the Word module is built from it too. Word and
// slides draw equations with office-math, and Excel draws a sheet's shapes with office-slides' code. The math module (Markdown's equations and the equation
// editor) is built from office-math on its own.
const sharedCrates = ['office-core', 'office-engine', 'office-wasm']
const word = ['office-math', 'office-slides', 'office-word', 'office-word-wasm']
const slides = ['office-math', 'office-slides', 'office-slides-wasm']
const sheets = ['office-slides', 'office-sheets', 'office-sheets-wasm']
const convert = ['office-sheets', 'office-slides', 'office-word', 'office-convert-wasm']
// The reset function lets src/engine/load.ts drop an editor's module's memory once no document of
// its format uses it, and start a fresh instance from the compiled code. The conversion worker
// is ended instead (src/lib/workerRpc.ts), so its module doesn't need one.
const reset = ['--experimental-reset-state-function']
const wordSplit = {
  output: 'office_word_on_demand.wasm',
  source: join(crates, 'office-word/src/view/on_demand.rs'),
  entries: 'office_word::view::on_demand::split::',
  // Code no other part of Word may call, so that it can't end up in both or only the first.
  moved: ['office_slides::view::draw::', 'office_slides::view::chart::', 'office_word::view::drawings::Shapes>::shape', 'office_word::view::border_art::', 'office_word::view::vml::shown', 'office_word::view::WordView>::drafted', 'office_word::view::WordView>::restyle', 'office_word::view::WordView>::save_style', 'office_word::view::WordView>::delete_style', 'office_word::view::style_make::', 'office_word::view::para_make::', 'office_word::view::WordView>::para_format', 'office_word::view::WordView>::set_para_format', 'office_word::view::WordView>::style_format', 'office_word::view::list_make::', 'office_word::view::WordView>::unlink_styles', 'office_word::view::WordView>::list_look', 'office_word::view::WordView>::save_list', 'office_word::view::WordView>::change_list', 'office_word::view::WordView>::list_styles', 'office_word::view::WordView>::name_list', 'office_word::view::WordView>::forget_list_style', 'office_word::view::WordView>::restart_list', 'office_word::view::WordView>::add_bullet_picture', 'office_word::view::WordView>::bullet_pictures', 'office_word::view::WordView>::style_takes_list', 'office_word::view::table_make::', 'office_word::view::table_looks::', 'office_word::view::table_cells::', 'office_word::view::WordView>::change_cells', 'office_word::view::WordView>::merge_cells', 'office_word::view::WordView>::split_cell', 'office_word::view::WordView>::mark_merge', 'office_word::view::WordView>::add_moved', 'office_word::view::WordView>::text_widths', 'office_word::view::WordView>::change_table', 'office_word::view::WordView>::put_resized', 'office_word::view::WordView>::mark_column', 'office_word::view::WordView>::mark_table', 'office_word::view::WordView>::review', 'office_word::view::section_make::', 'office_word::view::watermark::', 'office_word::view::WordView>::save_layout', 'office_word::view::WordView>::make_layout', 'office_word::view::WordView>::sections_of', 'office_word::view::WordView>::change_sections', 'office_word::view::WordView>::mark_section', 'office_word::sections::PagePatch>', 'office_word::view::WordView>::cut_section', 'office_word::view::WordView>::section_from', 'office_word::view::WordView>::break_section', 'office_word::view::WordView>::hold_break', 'office_word::view::WordView>::follow_header', 'office_word::view::WordView>::link_header', 'office_word::view::WordView>::copy_story', 'office_word::view::WordView>::set_watermark', 'office_word::view::WordView>::watermark', 'office_word::view::WordView>::read_watermark', 'office_word::view::WordView>::change_watermark', 'office_word::view::WordView>::add_watermark_picture', 'office_word::view::WordView>::entries', 'office_word::view::WordView>::numbers_from', 'office_word::view::WordView>::mark_headings', 'office_word::view::WordView>::mark_ids', 'office_word::view::WordView>::new_mark_id', 'office_word::view::WordView>::recode_table', 'office_word::view::WordView>::put_marks', 'office_word::view::WordView>::table_markup', 'office_word::view::WordView>::raw_markup', 'office_word::view::WordView>::list_of_blocks', 'office_word::view::WordView>::put_table', 'office_word::view::WordView>::read_markup', 'office_word::view::WordView>::rebuild_table', 'office_word::view::WordView>::page_followed', 'office_word::view::WordView>::pages_followed', 'office_word::view::WordView>::number_pages', 'office_word::view::WordView>::update_tables', 'office_word::view::WordView>::entry_look', 'office_word::view::WordView>::entry_markup', 'office_word::view::WordView>::update_table', 'office_word::view::WordView>::insert_table_of_contents', 'office_word::view::WordView>::put_contents', 'office_word::view::WordView>::remove_table', 'office_word::view::WordView>::start_tables', 'office_word::view::WordView>::tables_done', 'office_word::view::WordView>::bookmark_span', 'office_word::view::WordView>::boxes_of', 'office_word::view::WordView>::targets', 'office_word::view::WordView>::page_at', 'office_word::view::WordView>::page_number_of', 'office_word::view::WordView>::caption_numbers', 'office_word::view::WordView>::go_in', 'office_word::view::WordView>::go_back', 'office_word::view::WordView>::update_captions', 'office_word::view::WordView>::field_stories', 'office_word::view::WordView>::body_place', 'office_word::view::WordView>::reference_text', 'office_word::view::WordView>::update_fields', 'office_word::view::WordView>::number_shown', 'office_word::view::WordView>::set_result', 'office_word::view::WordView>::change_references', 'office_word::view::WordView>::field_inlines', 'office_word::view::WordView>::number_inlines', 'office_word::view::WordView>::caption_inlines', 'office_word::view::WordView>::captions', 'office_word::view::WordView>::caption_here', 'office_word::view::WordView>::item_here', 'office_word::view::WordView>::save_caption', 'office_word::view::WordView>::count_captions', 'office_word::view::WordView>::swap', 'office_word::view::WordView>::after_number', 'office_word::view::WordView>::add_caption', 'office_word::view::WordView>::change_caption', 'office_word::view::WordView>::remove_caption', 'office_word::view::WordView>::remove_paragraph', 'office_word::view::WordView>::target_range', 'office_word::view::WordView>::mark_around', 'office_word::view::WordView>::mark_for', 'office_word::view::WordView>::reference_here', 'office_word::view::WordView>::save_reference', 'office_word::view::WordView>::remove_reference', 'office_word::view::WordView>::add_bookmark', 'office_word::view::WordView>::take_bookmark', 'office_word::view::WordView>::save_figures', 'office_word::view::WordView>::figures_here', 'office_word::view::WordView>::references', 'office_word::view::WordView>::target_of', 'office_word::view::refs::', 'office_word::view::WordView>::save_shape', 'office_word::view::WordView>::drawing_xml', 'office_word::view::WordView>::shape_target', 'office_word::view::WordView>::target_shape', 'office_word::view::WordView>::reading_shapes', 'office_word::view::WordView>::picture_props', 'office_word::view::WordView>::shape_info', 'office_word::view::WordView>::change_shape', 'office_word::view::WordView>::edit_shape', 'office_word::view::WordView>::set_shape_looks', 'office_word::view::WordView>::change_preset', 'office_word::view::WordView>::give_text', 'office_word::view::WordView>::top_order', 'office_word::view::WordView>::picture_markup', 'office_word::view::WordView>::place_inside', 'office_word::view::WordView>::relate_picture', 'office_word::view::WordView>::set_wrap', 'office_word::view::WordView>::put_in_text', 'office_word::view::WordView>::insert_shape', 'office_word::view::shape_make::', 'office_word::view::control_make::', 'office_word::view::control_edit::', 'office_word::view::WordView>::controls_at', 'office_word::view::WordView>::open_at', 'office_word::view::WordView>::left_out', 'office_word::view::WordView>::restriction_allows', 'office_word::view::WordView>::may_edit', 'office_word::view::WordView>::open_beside', 'office_word::view::WordView>::restrict', 'office_word::view::WordView>::leave_open', 'office_word::view::WordView>::password_check', 'office_word::view::WordView>::control_here', 'office_word::view::WordView>::control_said_here', 'office_word::view::WordView>::blocks_of', 'office_word::view::WordView>::control_range', 'office_word::view::WordView>::control_outline', 'office_word::view::WordView>::put_control', 'office_word::view::WordView>::fill_control', 'office_word::view::WordView>::control_props', 'office_word::view::WordView>::prompt_of', 'office_word::view::WordView>::prompt_run', 'office_word::view::WordView>::drop_prompt', 'office_word::view::WordView>::line_ends', 'office_word::view::WordView>::select_prompt', 'office_word::view::WordView>::rekey_version', 'office_word::view::WordView>::new_control_key', 'office_word::view::WordView>::shut', 'office_word::view::WordView>::around', 'office_word::view::WordView>::locked_in', 'office_word::view::WordView>::spare_id', 'office_word::view::WordView>::rekey_pasted', 'office_word::view::WordView>::guard_controls', 'office_word::view::WordView>::controls_allow', 'office_word::view::WordView>::settle_controls', 'office_word::view::WordView>::ask_again', 'office_word::view::WordView>::put_marks_back', 'office_word::view::WordView>::all_controls', 'office_word::view::WordView>::control_with', 'office_word::view::WordView>::control_said', 'office_word::view::WordView>::control_info', 'office_word::view::WordView>::controls_said', 'office_word::view::WordView>::change_control', 'office_word::view::WordView>::settle_reviewed', 'office_word::view::WordView>::settle_empty', 'office_word::view::WordView>::as_it_looks', 'office_word::view::WordView>::fill_picture', 'office_word::view::WordView>::put_in_control', 'office_word::view::WordView>::know_prompts', 'office_word::view::WordView>::remove_control', 'office_word::view::WordView>::set_control', 'office_word::view::WordView>::insert_control', 'office_word::view::WordView>::new_control_id', 'office_word::view::WordView>::hold_blocks', 'office_engine::geometry::outlines', 'office_core::drawing::look::', 'office_word::view::WordView>::citation_sites', 'office_word::view::WordView>::cited_tags', 'office_word::view::WordView>::update_citations', 'office_word::view::WordView>::follow_sources', 'office_word::view::WordView>::citation_here', 'office_word::view::WordView>::remove_citation', 'office_word::view::WordView>::put_source', 'office_word::view::WordView>::save_source', 'office_word::view::WordView>::remove_source', 'office_word::view::WordView>::set_cite_style', 'office_word::view::WordView>::bibliography_markup', 'office_word::view::WordView>::rebuild_bibliography', 'office_word::view::WordView>::add_bibliography', 'office_word::view::WordView>::bibliography_here', 'office_word::view::WordView>::sources_said', 'office_word::view::cites::', 'office_word::cite::', 'office_word::sources::write_source', 'office_word::sources::styled', 'office_word::sources::style', 'office_word::sources::sources', 'office_word::view::WordView>::index_entries', 'office_word::view::WordView>::entries_said', 'office_word::view::WordView>::entry_here', 'office_word::view::WordView>::entry_inlines', 'office_word::view::WordView>::add_entry', 'office_word::view::WordView>::selected_words', 'office_word::view::WordView>::change_entry', 'office_word::view::WordView>::page_said', 'office_word::view::WordView>::bookmark_ends', 'office_word::view::WordView>::index_says', 'office_word::view::WordView>::rebuild_index', 'office_word::view::WordView>::index_width', 'office_word::view::WordView>::index_line', 'office_word::view::WordView>::index_here', 'office_word::view::WordView>::index_look', 'office_word::view::WordView>::save_index', 'office_word::view::WordView>::index_columns', 'office_word::view::WordView>::take_table', 'office_word::view::WordView>::table_width', 'office_word::view::index::Entry>::', 'office_word::view::index::Line>::', 'office_word::view::index::code', 'office_word::view::index::split', 'office_word::view::index::runs', 'office_word::view::index::order', 'office_word::view::index::place', 'office_word::view::index::sort', 'office_word::view::index::gist', 'office_word::view::index::joined', 'office_word::view::index::skeleton', 'office_word::view::index::part', 'office_word::view::toc::heading_runs', 'office_word::view::toc::read_entry', 'office_word::view::toc::Span>::find', 'office_word::revisions::resolve', 'office_word::cells::resolve', 'office_word::cells::take_apart', 'office_word::cells::put_together', 'office_word::cells::say_widths', 'office_word::view::WordView>::table_styles', 'office_word::view::WordView>::table_style_info', 'office_word::view::WordView>::drafted_table', 'office_word::view::WordView>::save_table_style', 'office_word::view::WordView>::delete_table_style', 'office_word::view::WordView>::set_table_style', 'office_word::view::WordView>::set_table_flag', 'office_word::view::WordView>::table_style_markup', 'office_word::view::WordView>::table_chain', 'office_word::view::agents::', 'office_word::view::WordView>::undo_agents', 'office_word::view::WordView>::take_agents_back', 'office_word::view::WordView>::drop_repeated_ids', 'office_word::view::WordView>::without_agents', 'office_word::view::WordView>::styles_without', 'office_word::view::WordView>::loses_words', 'office_word::view::WordView>::rewrite', 'office_word::view::WordView>::read_old', 'office_word::view::WordView>::read_para', 'office_word::view::WordView>::put_runs', 'office_word::view::rewrite::compare', 'office_word::view::rewrite::common', 'office_word::view::rewrite::tidied', 'office_word::view::rewrite::slide', 'office_word::view::rewrite::Old>::', 'office_word::view::WordView>::read_look', 'office_word::view::WordView>::give_look', 'office_word::view::WordView>::copy_shape', 'office_word::view::WordView>::paint_shape', 'office_word::view::WordView>::paint_cells', 'office_word::view::painter_cells::inherited', 'office_word::view::vml::paint', 'office_core::formats::xlsx::numfmt::', 'office_math::tex::', 'office_math::layout::', 'office_math::mhchem::', 'office_math::symbols::', 'office_engine::geometry::preset', 'office_engine::geometry::read_table', 'office_engine::geometry::Definition>::'],
  // The preset shapes' outlines, 111 KB, which only the geometry functions above read, the
  // pictures page borders are made of, and LaTeX's names for symbols and colors.
  data: [
    'office-engine/src/geometry/presets.dat', 'office-word/src/view/border_art.dat',
    'office-math/src/symbols.dat', 'office-math/src/text_symbols.dat', 'office-math/src/colors.dat',
  ].map((file) => join(crates, file)),
}
const sheetsSplit = {
  output: 'office_sheets_on_demand.wasm',
  source: join(crates, 'office-sheets/src/view/on_demand.rs'),
  entries: 'office_sheets::view::on_demand::split::',
  // Not all of `draw` and `geometry`: what reads a color or a fill for text, and works out a shape's points, is called
  // through a table, and stays.
  moved: [
    'office_slides::view::draw::Drawer>::',
    'office_slides::view::draw::paint',
    'office_slides::view::commands::SlidesView>::',
    'office_slides::view::blip::size',
    'office_sheets::view::controls::',
    'office_sheets::view::pivot::',
    'office_sheets::view::slicers::',
    'office_sheets::view::shape_edit::',
    'office_sheets::view::spark_edit::',
    'office_sheets::view::table_edit::answer',
    'office_sheets::view::names::answer',
    'office_sheets::view::SheetsView>::set_name',
    'office_sheets::view::trends::',
    'office_sheets::view::date_axis::',
    'office_core::formats::xlsx::chart::drawn_as',
    'office_core::formats::xlsx::chart::series_values',
    'office_sheets::view::print_comments::',
    'office_sheets::view::SheetsView>::set_page_setup_inner',
    'office_sheets::view::SheetsView>::header_items_inner',
    'office_sheets::view::SheetsView>::add_header_picture_inner',
    'office_sheets::view::SheetsView>::charts_inner',
    'office_sheets::view::SheetsView>::covering_charts_inner',
    'office_sheets::view::SheetsView>::add_chart_as_inner',
    'office_sheets::view::SheetsView>::set_chart_inner',
    'office_sheets::view::SheetsView>::protect_inner',
    'office_sheets::view::SheetsView>::password_check_inner',
    'office_sheets::view::SheetsView>::comment_inner',
    'office_sheets::view::SheetsView>::comments_inner',
    'office_sheets::view::SheetsView>::set_link_inner',
    'office_sheets::view::SheetsView>::set_link_tip_inner',
    'office_sheets::view::SheetsView>::find_place_inner',
    'office_sheets::view::SheetsView>::conditional_rules_inner',
    'office_sheets::view::SheetsView>::set_conditional_inner',
    'office_sheets::view::SheetsView>::delete_conditional_inner',
    'office_sheets::view::SheetsView>::set_validation_inner',
    'office_sheets::view::SheetsView>::clear_validation_inner',
    'office_sheets::view::SheetsView>::create_table_inner',
    'office_sheets::view::SheetsView>::rename_table_inner',
    'office_sheets::view::SheetsView>::set_alt_text_inner',
    'office_sheets::view::SheetsView>::autofill_inner',
    'office_sheets::view::SheetsView>::autofill_double_click_inner',
    'office_sheets::view::SheetsView>::fill_locked_inner',
    'office_sheets::view::SheetsView>::sort_plan_inner',
    'office_sheets::view::SheetsView>::sort_inner',
    'office_sheets::view::SheetsView>::filter_column_inner',
    'office_sheets::view::SheetsView>::toggle_filter_inner',
    'office_sheets::view::SheetsView>::set_filter_inner',
    'office_sheets::view::SheetsView>::clear_filter_inner',
    'office_sheets::view::SheetsView>::reapply_filter_inner',
    'office_sheets::view::SheetsView>::hide_lines_inner',
    'office_sheets::view::SheetsView>::group_lines_inner',
    'office_sheets::view::SheetsView>::fold_group_inner',
    'office_sheets::view::SheetsView>::show_levels_inner',
    'office_sheets::view::SheetsView>::clear_outline_inner',
    'office_sheets::view::SheetsView>::set_summary_inner',
    'office_sheets::view::SheetsView>::read_look',
    'office_sheets::view::SheetsView>::give_look',
    'office_sheets::view::SheetsView>::paint_rest',
    'office_sheets::view::SheetsView>::paint_rules',
    'office_sheets::view::SheetsView>::copy_rules',
    'office_sheets::functions::regex::',
    'office_sheets::functions::xpath::',
    'office_sheets::functions::ets::',
    'office_sheets::functions::bonds::',
    'office_sheets::functions::special::',
    'office_sheets::functions::complex::',
    'office_sheets::functions::dist::',
    'office_sheets::functions::regress::',
    'office_sheets::functions::engineering::',
    'office_sheets::functions::group::',
    'office_engine::geometry::outlines',
    'office_engine::geometry::preset',
    'office_engine::geometry::read_table',
    'office_engine::geometry::Definition>::from_table',
  ],
  data: [join(crates, 'office-engine/src/geometry/presets.dat'), join(crates, 'office-sheets/src/view/pivot/styles.dat')],
}
const slidesSplit = {
  output: 'office_slides_on_demand.wasm',
  source: join(crates, 'office-slides/src/view/on_demand.rs'),
  entries: 'office_slides::view::on_demand::split::',
  moved: [
    'office_slides::view::solid::',
    'office_slides::view::wordart::draw',
    'office_slides::view::chart::',
    'office_slides::view::looks::',
    'office_slides::view::SlidesView>::edit_designs',
    'office_slides::view::SlidesView>::add_layout',
    'office_slides::view::SlidesView>::delete_layout',
    'office_slides::view::SlidesView>::move_layout',
    'office_slides::view::SlidesView>::rename_design',
    'office_slides::view::SlidesView>::insert_placeholder',
    'office_slides::view::SlidesView>::copy_master',
    'office_slides::view::SlidesView>::delete_master',
    'office_slides::view::SlidesView>::move_master',
    'office_slides::view::SlidesView>::new_master',
    'office_slides::view::SlidesView>::apply_theme',
    'office_slides::view::SlidesView>::set_theme_color',
    'office_slides::view::SlidesView>::set_theme_font',
    'office_slides::view::SlidesView>::add_template',
    'office_slides::view::SlidesView>::set_size',
    'office_slides::view::SlidesView>::merge_cells',
    'office_slides::view::SlidesView>::split_cell',
    'office_slides::view::SlidesView>::fill_cells',
    'office_slides::view::SlidesView>::set_borders',
    'office_slides::view::SlidesView>::cells_look',
    'office_slides::view::SlidesView>::copy_format',
    'office_slides::view::SlidesView>::paint_format',
    'office_slides::view::SlidesView>::insert_clip',
    'office_slides::view::SlidesView>::play_clip',
    'office_slides::view::SlidesView>::set_poster',
    'office_slides::view::SlidesView>::animate',
    'office_slides::view::SlidesView>::animations',
    'office_slides::view::SlidesView>::comment',
    'office_slides::view::SlidesView>::comment_target',
    'office_slides::view::SlidesView>::commented_words',
    'office_slides::view::SlidesView>::change_shape',
    'office_slides::view::SlidesView>::adjusting',
    'office_slides::view::SlidesView>::adjust',
    'office_slides::view::SlidesView>::adjustments',
    'office_slides::view::SlidesView>::set_looks',
    'office_slides::view::SlidesView>::selected_looks',
    'office_slides::view::SlidesView>::set_background',
    'office_slides::view::SlidesView>::chart_info',
    'office_slides::view::SlidesView>::insert_chart',
    'office_slides::view::SlidesView>::edit_chart',
    'office_core::drawing::look::',
    'office_math::tex::',
    'office_math::layout::',
    'office_math::mhchem::',
    'office_math::symbols::',
    'office_engine::geometry::of',
    'office_engine::geometry::outlines',
    'office_engine::geometry::handles::handles',
  ],
  data: [
    'office-engine/src/geometry/handles.dat',
    'office-engine/src/geometry/warps.dat',
    'office-math/src/symbols.dat',
    'office-math/src/text_symbols.dat',
    'office-math/src/colors.dat',
  ].map((file) => join(crates, file)),
}
const wordJobs = [makeJob('office-word-wasm', 'src/engine/wasm', [...sharedCrates, ...word], reset, { split: wordSplit })]
// Built with its own feature graph so office-slides-wasm's default `math` feature (office-math)
// doesn't unify into Excel's WebAssembly module, and `office-sheets/split-on-demand` doesn't unify
// into office-convert-wasm.
const sheetsJobs = [makeJob('office-sheets-wasm', 'src/engine/wasm', [...sharedCrates, ...sheets], reset, { split: sheetsSplit })]
const officeJobs = [
  makeJob('office-slides-wasm', 'src/engine/wasm', [...sharedCrates, ...slides], reset, { split: slidesSplit }),
  makeJob('office-convert-wasm', 'src/engine/wasm', [...sharedCrates, ...convert], []),
  // Both convert older formats (src/engine/import), and share a folder.
  makeJob('office-ppt-wasm', 'src/engine/ppt/wasm', ['office-legacy', 'office-ppt-wasm'], []),
  makeJob('office-import-wasm', 'src/engine/ppt/wasm', ['office-legacy', 'office-import-wasm'], []),
  makeJob('office-crypt-wasm', 'src/engine/crypt/wasm', ['office-crypt-wasm'], []),
  makeJob('office-images-wasm', 'src/lib/images/wasm', ['office-images-wasm'], reset),
]
// Built with its own feature graph so rustybuzz's ttf-parser/variable-fonts doesn't inflate the
// office and math modules with unused gvar/cff2 code.
const pdfJobs = [makeJob('office-pdf-wasm', 'src/lib/pdf/wasm', ['office-pdf', 'office-pdf-wasm'], [])]
// Built with its own feature graph so office-word's office-math/omml-read (office-core) doesn't
// unify into the standalone math module.
const mathJobs = [makeJob('office-math-wasm', 'src/math/wasm', ['office-math', 'office-math-wasm'], [])]
// Which engine these are, for sharing (scripts/engine-id.mjs). It stays beside the modules and the
// page imports it from there, so it goes wherever they do: a dev server that's still running, or a
// changed interface that has the installed app's modules. Taken before the build, from what's built.
const idFile = join(root, 'src/engine/wasm/engine-id.json')
const idJson = `${JSON.stringify({ engine: engineId(root) })}\n`
// Modules of another engine aren't this source's, whatever the files' times say.
const sameEngine = existsSync(idFile) && readFileSync(idFile, 'utf8') === idJson
const oldOffice = officeJobs.filter(job => !isFresh(job) || (!sameEngine && EDITORS.includes(job.pkg)))
const oldSheets = sheetsJobs.filter(job => !isFresh(job) || !sameEngine)
const oldWord = wordJobs.filter(job => !isFresh(job) || !sameEngine)
// Until all of these are this source's.
if (oldOffice.length || oldSheets.length || oldWord.length) rmSync(idFile, { force: true })
const staleOffice = notKept(oldOffice)
const staleSheets = notKept(oldSheets)
const staleWord = notKept(oldWord)
const stalePdf = notKept(pdfJobs.filter(job => !isFresh(job)))
const staleMath = notKept(mathJobs.filter(job => !isFresh(job)))

let webJobs = []
let staleWeb = []
if (process.argv.includes('--web')) {
  // Unless set already: clang, and LLVM's ar, which knows WebAssembly objects.
  env.CC_wasm32_unknown_unknown ??= findExecutable('clang', env) ?? 'clang'
  env.AR_wasm32_unknown_unknown ??= findExecutable('llvm-ar', env) ?? 'llvm-ar'
  // Its own workspace, with its own lock file (crates/collab-wasm/Cargo.toml).
  // Its own target directory (unless CARGO_TARGET_DIR says otherwise), so it builds while the
  // engines do instead of waiting for their lock, and CI's cache of that workspace holds it.
  const target = process.env.CARGO_TARGET_DIR ? env.CARGO_TARGET_DIR : join(crates, 'collab-wasm', 'target')
  webJobs = [makeJob('collab-wasm', 'src/collab/wasm', ['collab-wasm'], [], {
    cwd: join(crates, 'collab-wasm'),
    target,
    shared: scriptMtime,
    simd: false,
    optimize: false,
  })]
  staleWeb = webJobs.filter(job => !isFresh(job))
}

// Run the workspace groups sequentially on the shared Cargo target dir while collab-wasm builds
// in parallel in its own target dir.
await Promise.all([
  (async () => {
    if (part !== 'word') {
      await build(staleOffice, officeJobs)
      await build(staleSheets, sheetsJobs)
    }
    if (part === 'office') return
    await build(staleWord, wordJobs)
    await build(stalePdf, pdfJobs)
    await build(staleMath, mathJobs)
  })(),
  build(staleWeb, webJobs),
])

// The single module the Office formats were built into before they were split. Left behind, it
// would let an import of it that was missed keep working here and fail in a clean build.
const engineOut = join(root, 'src/engine/wasm')
if (existsSync(engineOut)) {
  for (const file of readdirSync(engineOut)) {
    if (/^office_wasm(_bg)?\.(js|d\.ts|wasm|wasm\.d\.ts)$/.test(file)) {
      rmSync(join(engineOut, file))
      console.log(`Removed the old ${join('src/engine/wasm', file)}`)
    }
  }
}
writeFileSync(idFile, idJson)
