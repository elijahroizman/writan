// Collects the license of every open-source package that ships in Writan: the npm packages in
// the app and in each plugin, and the Rust crates in the native app. Writes public/licenses.json,
// which Settings › General › Open-source licenses shows. Runs as part of `npm run build`.
//
// Fingerprints the script, lockfiles, manifests, Cargo configs, bundled notices, and every
// resolved package manifest and notice file read during generation so warm runs skip cargo
// metadata and node_modules traversal in milliseconds. Pass --force to regenerate unconditionally.

import { execFile } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, statSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

// The release builds get the file from one job, since collecting it again takes 36 s on Windows
// (.github/workflows/build.yml).
if (process.env.WRITAN_LICENSES === 'prebuilt') {
  const { packages } = JSON.parse(readFileSync(new URL('../public/licenses.json', import.meta.url), 'utf8'))
  if (!packages?.length) throw new Error('public/licenses.json lists no packages')
  console.log(`licenses: ${packages.length} packages, collected already`)
  process.exit(0)
}

const execFileAsync = promisify(execFile)
const scriptPath = fileURLToPath(import.meta.url)
const root = join(dirname(scriptPath), '..')
const outputPath = join(root, 'public', 'licenses.json')
const cachePath = join(root, 'node_modules', '.cache', 'writan-licenses.json')
const force = process.argv.includes('--force')

const BUNDLED_FONT_LICENSES = [
  ['Carlito', 'OFL-Carlito.txt', 'https://github.com/googlefonts/carlito'],
  ['Caladea', 'OFL-Caladea.txt', 'https://github.com/huertatipografica/Caladea'],
  ['Liberation Sans, Serif and Mono', 'LICENSE-Liberation.txt', 'https://github.com/liberationfonts/liberation-fonts'],
  ['Writan Sans Narrow (from Liberation Sans)', 'LICENSE-Liberation.txt', 'https://github.com/liberationfonts/liberation-fonts'],
  ['Noto Sans, Noto Sans Arabic and Noto Sans Math', 'pdf/OFL-Noto.txt', 'https://github.com/notofonts/notofonts.github.io'],
  // Equations (crates/office-math). The GUST Font License is the LaTeX Project Public License.
  ['Latin Modern Math', 'math/GUST-FONT-LICENSE.txt', 'https://www.gust.org.pl/projects/e-foundry/lm-math', 'LPPL-1.3c'],
]

const ADAPTED_CODE_LICENSES = [
  // Themes: the editor, custom CSS's safety checks, the Open VSX search and the agent tools.
  ['T3 Code (themes)', 'T3-Code-LICENSE.txt', 'https://github.com/pingdotgg/t3code'],
  // Pattern fills on slides: the table in crates/office-slides/src/view/pattern.rs.
  ['gowemf (fill patterns)', 'gowemf-LICENSE.txt', 'https://github.com/mgilbir/gowemf'],
]

const BUNDLED_DATA_LICENSE = 'tessdata_fast-LICENSE.txt'

function sha256Buffer(buf) {
  return createHash('sha256').update(buf).digest('hex')
}

function cargoConfigPaths() {
  const cargoHome = process.env.CARGO_HOME || join(homedir(), '.cargo')
  const candidates = [
    join(cargoHome, 'config.toml'),
    join(cargoHome, 'config'),
    join(root, '.cargo', 'config.toml'),
    join(root, '.cargo', 'config'),
    join(root, 'crates', '.cargo', 'config.toml'),
    join(root, 'crates', '.cargo', 'config'),
    join(root, 'src-tauri', '.cargo', 'config.toml'),
    join(root, 'src-tauri', '.cargo', 'config'),
  ]
  return [...new Set(candidates)].sort()
}

function computeCoreInputHash() {
  const hash = createHash('sha256')
  const cratesDir = join(root, 'crates')
  const crateManifests = readdirSync(cratesDir)
    .filter((name) => name !== 'target' && !name.startsWith('.'))
    .sort()
    .map((name) => join(root, 'crates', name, 'Cargo.toml'))
    .filter((full) => existsSync(full))

  const inputs = [
    scriptPath,
    join(root, 'package.json'),
    join(root, 'package-lock.json'),
    join(root, 'node_modules', '.package-lock.json'),
    join(root, 'src-tauri', 'Cargo.toml'),
    join(root, 'src-tauri', 'Cargo.lock'),
    join(root, 'crates', 'Cargo.toml'),
    join(root, 'crates', 'Cargo.lock'),
    ...crateManifests,
    ...cargoConfigPaths(),
    ...BUNDLED_FONT_LICENSES.map(([, file]) => join(root, 'src', 'engine', 'fonts', file)),
    ...ADAPTED_CODE_LICENSES.map(([, file]) => join(root, 'assets', 'third-party', file)),
    join(root, 'assets', 'third-party', BUNDLED_DATA_LICENSE),
  ]

  for (const full of inputs) {
    hash.update(full).update('\0')
    if (existsSync(full)) {
      hash.update('1\0').update(readFileSync(full)).update('\0')
    } else {
      hash.update('0\0')
    }
  }
  return hash.digest('hex')
}

function resolvedEntriesMatch(entries, same) {
  if (!Array.isArray(entries) || entries.length === 0) return false
  for (const entry of entries) {
    if (typeof entry?.path !== 'string') return false
    try {
      if (!same(statSync(entry.path), entry)) return false
    } catch {
      return false
    }
  }
  return true
}

const coreInputHash = computeCoreInputHash()
if (!force && existsSync(outputPath) && existsSync(cachePath)) {
  try {
    const cached = JSON.parse(readFileSync(cachePath, 'utf8'))
    if (
      cached.coreInputHash === coreInputHash
      && resolvedEntriesMatch(cached.resolvedInputs, (st, e) => st.size === e.size && st.mtimeMs === e.mtimeMs)
      && resolvedEntriesMatch(cached.resolvedDirs, (st, e) => st.isDirectory() && st.mtimeMs === e.mtimeMs)
      && cached.outputHash === sha256Buffer(readFileSync(outputPath))
    ) {
      process.exit(0)
    }
  } catch {
    // Corrupt cache file: regenerate cleanly below.
  }
}

const resolvedFiles = new Set()
const trackedDirs = new Set()
function readTrackedText(filePath) {
  resolvedFiles.add(filePath)
  return readFileSync(filePath, 'utf8')
}

const pkg = JSON.parse(readTrackedText(join(root, 'package.json')))

/** npm packages each plugin bundles (plugins/<id>/vite.config.ts builds them). */
const PLUGIN_PACKAGES = {
  LaTeX: ['@codemirror/commands', '@codemirror/legacy-modes', '@codemirror/language', '@codemirror/search', '@codemirror/view'],
}

const TEMPLATES = {
  MIT: (holder) => `MIT License

Copyright (c) ${holder}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`,
  ISC: (holder) => `ISC License

Copyright (c) ${holder}

Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.`,
}

function holderOf(meta) {
  const author = typeof meta.author === 'string' ? meta.author.replace(/\s*[<(].*$/, '') : meta.author?.name
  return author || `the ${meta.name} authors`
}

const LICENSE_FILE = /^(licen[cs]e|copying|notice|third[-_]party[-_]notices)([.-].*)?$/i
const texts = new Map()

/** Store each distinct text once; packages point at it by id. */
function textId(text) {
  const id = createHash('sha1').update(text).digest('hex').slice(0, 12)
  texts.set(id, text)
  return id
}

function licenseFiles(dir) {
  const files = []
  let names = []
  try {
    names = readdirSync(dir)
    trackedDirs.add(dir)
  } catch {
    return files
  }
  for (const name of names.sort()) {
    const path = join(dir, name)
    if (LICENSE_FILE.test(name) && statSync(path).isFile()) files.push({ file: name, text: textId(readTrackedText(path).trim()) })
    // Bundled fonts and the like keep their licenses in a folder (docx-editor's licenses/).
    else if (/^licen[cs]es$/i.test(name) && statSync(path).isDirectory()) {
      trackedDirs.add(path)
      for (const inner of readdirSync(path).sort()) {
        const innerPath = join(path, inner)
        if (statSync(innerPath).isFile()) files.push({ file: `${name}/${inner}`, text: textId(readTrackedText(innerPath).trim()) })
      }
    }
  }
  return files
}

/** Where Node would find `name` from `fromDir`. */
function resolvePackage(name, fromDir) {
  for (let dir = fromDir; ; dir = dirname(dir)) {
    const candidate = join(dir, 'node_modules', name, 'package.json')
    if (existsSync(candidate)) return dirname(candidate)
    if (dirname(dir) === dir) return null
  }
}

function npmPackages(names, group) {
  const seen = new Map()
  const walk = (name, fromDir) => {
    const dir = resolvePackage(name, fromDir)
    if (!dir || seen.has(dir)) return
    const meta = JSON.parse(readTrackedText(join(dir, 'package.json')))
    const license = typeof meta.license === 'string' ? meta.license : (meta.license?.type ?? (meta.licenses ?? []).map((l) => l.type).join(' OR ')) || 'See files'
    let files = licenseFiles(dir)
    // Some packages publish no license file; the license still asks for its notice.
    if (!files.length && TEMPLATES[license]) files = [{ file: `${license} (from package.json)`, text: textId(TEMPLATES[license](holderOf(meta))) }]
    seen.set(dir, {
      group,
      name: meta.name,
      version: meta.version,
      license,
      homepage: typeof meta.homepage === 'string' ? meta.homepage : typeof meta.repository === 'string' ? meta.repository : meta.repository?.url?.replace(/^git\+/, '').replace(/\.git$/, ''),
      files,
    })
    for (const dep of Object.keys({ ...meta.dependencies, ...meta.optionalDependencies })) walk(dep, dir)
  }
  for (const name of names) walk(name, root)
  // The same version can be installed in two places; list it once.
  const unique = new Map([...seen.values()].map((p) => [`${p.name}@${p.version}`, p]))
  return [...unique.values()]
}

async function cratePackages(manifestRel, group, extraArgs = []) {
  let metadata
  try {
    const { stdout } = await execFileAsync('cargo', ['metadata', '--format-version', '1', ...extraArgs, '--manifest-path', join(root, manifestRel)], {
      encoding: 'utf8',
      maxBuffer: 256 * 1024 * 1024,
    })
    metadata = JSON.parse(stdout)
  } catch (err) {
    // A list without the crates would claim to be complete; don't write one.
    throw new Error(`licenses: cargo metadata failed for ${manifestRel}, so the Rust crates can't be listed: ${err.message}`)
  }
  const ours = new Set(metadata.workspace_members)
  const inGraph = new Set(metadata.resolve.nodes.map((n) => n.id))
  for (const p of metadata.packages) {
    if (inGraph.has(p.id) && p.manifest_path && existsSync(p.manifest_path)) {
      resolvedFiles.add(p.manifest_path)
    }
  }
  return metadata.packages
    .filter((p) => inGraph.has(p.id) && !ours.has(p.id))
    .map((p) => {
      const license = p.license ?? (p.license_file ? 'See files' : 'Unknown')
      let files = licenseFiles(dirname(p.manifest_path))
      // A crate can name its license file anything (license-file in Cargo.toml).
      if (p.license_file) {
        const declared = join(dirname(p.manifest_path), p.license_file)
        if (existsSync(declared) && !files.some((f) => join(dirname(p.manifest_path), f.file) === declared)) {
          files.push({ file: p.license_file, text: textId(readTrackedText(declared).trim()) })
        }
      }
      // Dual-licensed crates that publish no file: take the MIT option, with its notice.
      if (!files.length && /\bMIT\b/.test(license)) {
        const holder = p.authors?.length ? p.authors.map((a) => a.replace(/\s*<.*$/, '')).join(', ') : `the ${p.name} authors`
        files = [{ file: 'MIT (from Cargo.toml)', text: textId(TEMPLATES.MIT(holder)) }]
      }
      return { group, name: p.name, version: p.version, license, homepage: p.homepage ?? p.repository ?? `https://crates.io/crates/${p.name}`, files }
    })
}

/** Fonts shipped directly with the Rust engine's renderer. */
function bundledFonts() {
  const fonts = join(root, 'src', 'engine', 'fonts')
  return BUNDLED_FONT_LICENSES.map(([name, file, homepage, license = 'OFL-1.1']) => ({
    group: 'App',
    name,
    version: 'bundled',
    license,
    homepage,
    files: [{ file, text: textId(readTrackedText(join(fonts, file)).trim()) }],
  }))
}

/** Code adapted from other projects rather than installed as a package. */
function adaptedCode() {
  return ADAPTED_CODE_LICENSES.map(([name, file, homepage]) => ({
    group: 'App',
    name,
    version: 'adapted',
    license: 'MIT',
    homepage,
    files: [{ file, text: textId(readTrackedText(join(root, 'assets', 'third-party', file)).trim()) }],
  }))
}

/** Data files shipped with the app: the English text recognition model. */
function bundledData() {
  return [{
    group: 'App',
    name: 'Tesseract English language data (tessdata_fast)',
    version: 'bundled',
    license: 'Apache-2.0',
    homepage: 'https://github.com/tesseract-ocr/tessdata_fast',
    files: [{ file: BUNDLED_DATA_LICENSE, text: textId(readTrackedText(join(root, 'assets', 'third-party', BUNDLED_DATA_LICENSE)).trim()) }],
  }]
}

const byName = (a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version)
// Run the two cargo metadata queries concurrently while walking npm packages.
const nativeCratesPromise = cratePackages(join('src-tauri', 'Cargo.toml'), 'Native app (Rust)')
const engineCratesPromise = cratePackages(join('crates', 'Cargo.toml'), 'Document engine (Rust/WASM)', ['--filter-platform', 'wasm32-unknown-unknown'])

const appNpm = npmPackages([...Object.keys(pkg.dependencies), 'libheif-js'], 'App').sort(byName)
const pluginNpm = Object.entries(PLUGIN_PACKAGES).flatMap(([plugin, names]) => npmPackages(names, `${plugin} plugin`).sort(byName))
const [nativeCrates, engineCrates] = await Promise.all([nativeCratesPromise, engineCratesPromise])

const packages = [
  // libheif-js decodes HEIC the system can't, in the Images viewer, which ships inside the app.
  ...appNpm,
  ...pluginNpm,
  ...nativeCrates.sort(byName),
  ...engineCrates.sort(byName),
  ...bundledFonts(),
  ...adaptedCode(),
  ...bundledData(),
]

// Sort text IDs so parallel Cargo metadata completion order never changes the output bytes.
const sortedTexts = Object.fromEntries([...texts.entries()].sort(([a], [b]) => a.localeCompare(b)))
const json = JSON.stringify({ packages, texts: sortedTexts })
const outputTmp = `${outputPath}.tmp-${process.pid}`
writeFileSync(outputTmp, json)
renameSync(outputTmp, outputPath)

const resolvedInputs = [...resolvedFiles].sort().map((filePath) => {
  const st = statSync(filePath)
  return { path: filePath, size: st.size, mtimeMs: st.mtimeMs }
})
const resolvedDirs = [...trackedDirs].sort().map((dirPath) => {
  const st = statSync(dirPath)
  return { path: dirPath, mtimeMs: st.mtimeMs }
})
mkdirSync(dirname(cachePath), { recursive: true })
const cacheTmp = `${cachePath}.tmp-${process.pid}`
writeFileSync(cacheTmp, JSON.stringify({ coreInputHash, resolvedInputs, resolvedDirs, outputHash: sha256Buffer(Buffer.from(json)) }))
renameSync(cacheTmp, cachePath)
console.log(`licenses: ${packages.length} packages, ${texts.size} license texts`)
