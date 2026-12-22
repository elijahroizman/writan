// Macro-enabled files, templates and slide shows: each opens in its editor, an edit and a save keep
// the file's own type and its macros byte for byte, a template opens as a new document, and Save As
// never makes a file Office refuses (a type that doesn't match the name, or macros in a .docx).
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, tabs, dialogText, settled } from './harness.mjs'

const OOXML = 'application/vnd.openxmlformats-officedocument.'
const TYPES = {
  docx: `${OOXML}wordprocessingml.document.main+xml`,
  docm: 'application/vnd.ms-word.document.macroEnabled.main+xml',
  dotx: `${OOXML}wordprocessingml.template.main+xml`,
  dotm: 'application/vnd.ms-word.template.macroEnabledTemplate.main+xml',
  pptx: `${OOXML}presentationml.presentation.main+xml`,
  pptm: 'application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml',
  ppsx: `${OOXML}presentationml.slideshow.main+xml`,
  ppsm: 'application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml',
  potx: `${OOXML}presentationml.template.main+xml`,
  potm: 'application/vnd.ms-powerpoint.template.macroEnabled.main+xml',
  xlsx: `${OOXML}spreadsheetml.sheet.main+xml`,
  xlsm: 'application/vnd.ms-excel.sheet.macroEnabled.main+xml',
  xltx: `${OOXML}spreadsheetml.template.main+xml`,
  xltm: 'application/vnd.ms-excel.template.macroEnabled.main+xml',
}
const family = (ext) => ({ d: 'docx', p: 'pptx', x: 'xlsx' })[ext[0]]
const FOLDER = { docx: 'word', pptx: 'ppt', xlsx: 'xl' }
const MAIN = { docx: 'word/document.xml', pptx: 'ppt/presentation.xml', xlsx: 'xl/workbook.xml' }
const VBA = Uint8Array.from({ length: 3000 }, (_, i) => (i * 7919) % 251)

/** The layout-check sample of its kind as an `ext` file, with a (made-up) macro project if it can have one. */
async function make(ext) {
  const base = family(ext)
  const zip = await JSZip.loadAsync(readFileSync(join(import.meta.dirname, `../samples/L1-layout-check.${base}`)))
  let types = (await zip.file('[Content_Types].xml').async('string')).replace(TYPES[base], TYPES[ext])
  if (ext.endsWith('m')) {
    const [folder, name] = MAIN[base].split('/')
    zip.file(`${folder}/vbaProject.bin`, VBA)
    types = types.replace('</Types>', `<Override PartName="/${folder}/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/></Types>`)
    const rels = `${folder}/_rels/${name}.rels`
    const xml = await zip.file(rels).async('string')
    zip.file(rels, xml.replace('</Relationships>', '<Relationship Id="rIdVba" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>'))
  }
  zip.file('[Content_Types].xml', types)
  return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
}

const { browser, page, logs } = await launch()
await start(page)
const put = (path, bytes) => page.evaluate(([p, b]) => window.__fake.files.set(p, Object.assign(Uint8Array.from(atob(b), (c) => c.charCodeAt(0)), { mtime: 1 })), [path, Buffer.from(bytes).toString('base64')])
const read = async (path) => {
  const text = await page.evaluate((p) => {
    const bytes = window.__fake.files.get(p)
    if (!bytes) return null
    let s = ''
    for (let i = 0; i < bytes.length; i += 32768) s += String.fromCharCode(...bytes.subarray(i, i + 32768))
    return btoa(s)
  }, path)
  return text && JSZip.loadAsync(Buffer.from(text, 'base64'))
}
const active = () => page.evaluate(() => {
  const s = window.__workspace.useWorkspace.getState()
  const t = s.tabs.find((t) => t.id === s.activeId)
  return t && { id: t.id, title: t.title, path: t.path, dirty: t.dirty }
})
const ready = () => page.waitForFunction(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId), null, { timeout: 30000 })
const save = (opts) => page.evaluate((o) => window.__workspace.useWorkspace.getState().save(undefined, o), opts)
const saveTo = async (path, opts) => {
  await page.evaluate((p) => (window.__fake.savePath = p), path)
  return save(opts)
}
const suggested = () => page.evaluate(() => window.__fake.saveDialogs.at(-1))
/** One small edit that reaches the main part. */
async function edit(kind) {
  await page.evaluate((kind) => {
    const engine = window.__collab.tabEngines.get(window.__workspace.useWorkspace.getState().activeId)
    engine.run(kind === 'docx' ? { cmd: 'insertText', text: 'Zq' } : kind === 'pptx' ? { cmd: 'addSlide', after: 0, layout: null } : { cmd: 'addSheet' })
  }, kind)
  return settled(async () => (await active()).dirty, Boolean)
}
/** What's wrong with the file at `path` as an `ext` file, or ''. */
async function wrong(path, ext) {
  const zip = await read(path)
  if (!zip) return 'not saved'
  const types = await zip.file('[Content_Types].xml').async('string')
  if (!types.includes(`"${TYPES[ext]}"`)) return `its type is ${/[^"]*\.main\+xml/.exec(types)?.[0]}`
  const vba = await zip.file(`${FOLDER[family(ext)]}/vbaProject.bin`)?.async('uint8array')
  if (ext.endsWith('m') !== !!vba) return vba ? 'it has macros' : 'its macros are gone'
  return vba && Buffer.compare(Buffer.from(vba), Buffer.from(VBA)) ? 'its macros changed' : ''
}

const MAKES = { dotx: 'docx', dotm: 'docm', potx: 'pptx', potm: 'pptm', xltx: 'xlsx', xltm: 'xlsm' }
const original = {}
for (const ext of Object.keys(TYPES)) {
  original[ext] = await make(ext)
  const path = `/office/File.${ext}`
  await put(path, original[ext])
  await open(page, path)
  await ready()
  await settled(() => page.evaluate(() => !!window.__collab.tabEngines.get(window.__workspace.useWorkspace.getState().activeId)), Boolean)
  const tab = await active()
  const template = MAKES[ext]
  check(`.${ext} opens${template ? ' as a new document' : ''}`, tab?.title === 'File' && tab.path === (template ? null : path) && !tab.dirty, JSON.stringify(tab))
  const opened = tab?.path === (template ? null : path)
  const edited = opened && (await edit(family(ext)))
  if (template) {
    const to = `/office/From ${ext}.${template}`
    await saveTo(to)
    check(`.${ext}: its document is suggested as .${template}, beside it`, (await suggested()) === `/office/File.${template}`, await suggested())
    const problem = await wrong(to, template)
    check(`.${ext}: the document made from it is a real .${template}`, edited && !problem, problem)
  } else {
    await save()
    const problem = await wrong(path, ext)
    check(`.${ext}: an edited file keeps its type${ext.endsWith('m') ? ' and macros' : ''}`, edited && !(await active()).dirty && !problem, problem)
  }
  const now = await read(path)
  if (template) check(`.${ext}: the template isn't touched`, !(await wrong(path, ext)) && (await now.file(MAIN[family(ext)]).async('string')) === (await (await JSZip.loadAsync(original[ext])).file(MAIN[family(ext)]).async('string')))
}

// Save As between types: the file on disk matches its name, and goes on matching.
const tabFor = async (path) => {
  const tab = (await tabs(page)).find((t) => t.path === path)
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), tab.id)
}
await tabFor('/office/File.docm')
// It says why in a dialog, which the save waits for.
const refused = saveTo('/office/Copy.docx', { saveAs: true })
await page.getByText('can’t hold them').waitFor()
check('Save As suggests a macro-enabled file’s own type', (await suggested()) === '/office/File.docm', await suggested())
const said = await dialogText(page)
check('Save As won’t drop macros without a word', /macros/.test(said ?? '') && !(await read('/office/Copy.docx')), said)
await page.keyboard.press('Escape')
await refused
await saveTo('/office/Letterhead.dotm', { saveAs: true })
check('a .docm saved as .dotm is a template with its macros', !(await wrong('/office/Letterhead.dotm', 'dotm')), await wrong('/office/Letterhead.dotm', 'dotm'))
await edit('docx')
await save()
check('…and still is after the next save', !(await active()).dirty && !(await wrong('/office/Letterhead.dotm', 'dotm')), await wrong('/office/Letterhead.dotm', 'dotm'))
await tabFor('/office/File.pptx')
await saveTo('/office/Show.ppsx', { saveAs: true })
check('a .pptx saved as .ppsx is a slide show', !(await wrong('/office/Show.ppsx', 'ppsx')), await wrong('/office/Show.ppsx', 'ppsx'))

// Restoring a version from when the file had another type.
const restore = (path, ext) => page.evaluate(async ([p, bytes]) => {
  const ws = window.__workspace.useWorkspace.getState()
  return ws.restoreVersion(ws.tabs.find((t) => t.path === p).id, Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0)), 'Restored')
}, [path, Buffer.from(original[ext]).toString('base64')])
check('a version that was a template comes back as the file’s type', (await restore('/office/File.xlsx', 'xltx')) && !(await wrong('/office/File.xlsx', 'xlsx')), await wrong('/office/File.xlsx', 'xlsx'))
const denied = restore('/office/File.xlsx', 'xlsm')
await page.getByText('can’t hold them').waitFor()
await page.keyboard.press('Escape')
check('a version with macros isn’t put in a file that can’t hold them', !(await denied) && !(await wrong('/office/File.xlsx', 'xlsx')))

// Browsers from before 2023 can't unpack a zip's parts themselves.
await page.evaluate(() => (window.DecompressionStream = class { constructor() { throw new TypeError('deflate-raw') } }))
await tabFor('/office/Show.ppsx')
await saveTo('/office/Plain.pptx', { saveAs: true })
check('an older browser still saves the right type', !(await wrong('/office/Plain.pptx', 'pptx')), await wrong('/office/Plain.pptx', 'pptx'))
await tabFor('/office/File.pptm')
const again = saveTo('/office/NoMacros.pptx', { saveAs: true })
await page.getByText('can’t hold them').waitFor()
check('and still won’t drop macros', !(await read('/office/NoMacros.pptx')))
await page.keyboard.press('Escape')
await again

await done(browser, logs)
