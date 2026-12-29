// Each document type in src/lib/kinds.ts needs its editor, its color and its file associations elsewhere.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const kinds = read('src/lib/kinds.ts').split(/\n  \{\n/).slice(1).map((entry) => ({
  id: /^ {4}id: '([\w-]+)',$/m.exec(entry)[1],
  color: /color: 'var\((--kind-[\w-]+)\)'/.exec(entry)[1],
  extensions: [.../ extensions: \[([^\]]*)\]/.exec(entry)[1].matchAll(/'([^']+)'/g)].map((m) => m[1]),
}))

test('every kind has an editor and a color', () => {
  assert.ok(kinds.length >= 9)
  const loader = read('src/components/editorLoader.ts')
  const css = read('src/styles/app.css')
  for (const { id, color } of kinds) {
    assert.match(loader, new RegExp(`\\b${id}: \\(\\) => import\\(`), `src/components/editorLoader.ts has no loader for ${id}`)
    assert.match(css, new RegExp(`${color}:`), `src/styles/app.css has no ${color}`)
  }
})

test('every kind is associated with its files', () => {
  const associations = new Set(JSON.parse(read('src-tauri/tauri.conf.json')).bundle.fileAssociations.flatMap((a) => a.ext))
  // Opened from Writan, but not offered in the system's file manager.
  const inside = new Set(['tsv', 'bib', 'sty', 'cls'])
  for (const { id, extensions } of kinds) for (const ext of extensions.filter((e) => !inside.has(e))) assert.ok(associations.has(ext), `src-tauri/tauri.conf.json has no file association for .${ext} (${id})`)
})

// The right-click menu's lists (docs/internals/file-manager-menus.md). macOS names types its own way:
// these are what UTType(filenameExtension:) gives on macOS 26, null for a type it doesn't have.
const OOXML = 'org.openxmlformats.'
const UTI = {
  docx: `${OOXML}wordprocessingml.document`, docm: `${OOXML}wordprocessingml.document.macroenabled`, dotx: `${OOXML}wordprocessingml.template`, dotm: `${OOXML}wordprocessingml.template.macroenabled`,
  doc: 'com.microsoft.word.doc', rtf: 'public.rtf', odt: 'org.oasis-open.opendocument.text',
  pptx: `${OOXML}presentationml.presentation`, pptm: `${OOXML}presentationml.presentation.macroenabled`, ppsx: `${OOXML}presentationml.slideshow`, ppsm: `${OOXML}presentationml.slideshow.macroenabled`,
  potx: `${OOXML}presentationml.template`, potm: `${OOXML}presentationml.template.macroenabled`, ppt: 'com.microsoft.powerpoint.ppt', odp: 'org.oasis-open.opendocument.presentation',
  xlsx: `${OOXML}spreadsheetml.sheet`, xlsm: `${OOXML}spreadsheetml.sheet.macroenabled`, xltx: `${OOXML}spreadsheetml.template`, xltm: `${OOXML}spreadsheetml.template.macroenabled`,
  xls: 'com.microsoft.excel.xls', xlsb: 'com.microsoft.excel.sheet.binary.macroenabled', ods: 'org.oasis-open.opendocument.spreadsheet',
  csv: 'public.comma-separated-values-text', tsv: 'public.tab-separated-values-text', pdf: 'com.adobe.pdf', md: 'net.daringfireball.markdown', markdown: 'net.daringfireball.markdown', txt: 'public.plain-text', tex: null,
  png: 'public.png', jpg: 'public.jpeg', jpeg: 'public.jpeg', heic: 'public.heic', heif: 'public.heif', webp: 'org.webmproject.webp', avif: 'public.avif', gif: 'com.compuserve.gif', bmp: 'com.microsoft.bmp',
  tif: 'public.tiff', tiff: 'public.tiff', ico: 'com.microsoft.ico', svg: 'public.svg-image', emf: null, wmf: null,
}

test('every kind has Open in Writan in the file managers', () => {
  const mime = { tsv: 'text/tab-separated-values' }
  for (const { ext, mimeType } of JSON.parse(read('src-tauri/tauri.conf.json')).bundle.fileAssociations) for (const e of ext) mime[e] = mimeType
  const windows = read('src-tauri/windows/hooks.nsh')
  const mac = read('src-tauri/Info.plist')
  const menus = 'src-tauri/linux/menus/'
  const nautilus = read(`${menus}writan-nautilus.py`)
  const dolphin = read(`${menus}writan-open.desktop`)
  const nemo = read(`${menus}writan-open.nemo_action`)
  // Text a LaTeX document uses, opened from Writan.
  const inside = new Set(['bib', 'sty', 'cls'])
  for (const ext of kinds.flatMap((k) => k.extensions).filter((e) => !inside.has(e))) {
    assert.ok(windows.includes(`!insertmacro \${macro} ".${ext}"`), `src-tauri/windows/hooks.nsh has no .${ext} in WritanTypes`)
    assert.ok(nautilus.includes(`"${mime[ext]}"`), `writan-nautilus.py has no ${mime[ext]} (.${ext})`)
    assert.notEqual(UTI[ext], undefined, `UTI has no .${ext}`)
    // The others match a type's subtypes too, and source code is one of plain text's.
    if (ext === 'txt') continue
    assert.match(dolphin, new RegExp(`[=;]${RegExp.escape(mime[ext])};`), `writan-open.desktop has no ${mime[ext]} (.${ext})`)
    assert.match(nemo, new RegExp(`[=;]${RegExp.escape(mime[ext])};`), `writan-open.nemo_action has no ${mime[ext]} (.${ext})`)
    if (UTI[ext]) assert.ok(mac.includes(`<string>${UTI[ext]}</string>`), `src-tauri/Info.plist has no ${UTI[ext]} (.${ext})`)
  }
})

test('the LaTeX editor puts file contents in with textContent, never as HTML', () => {
  for (const file of readdirSync(new URL('../../src/editors/latex', import.meta.url)).filter((f) => /\.tsx?$/.test(f))) {
    assert.doesNotMatch(read(`src/editors/latex/${file}`), /\.innerHTML\s*=|\.outerHTML\s*=|insertAdjacentHTML/, file)
  }
})
