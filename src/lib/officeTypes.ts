// Office's file types beyond .docx, .pptx and .xlsx: macro-enabled files, templates and slide
// shows. Inside they are the same formats, but the main part's content type says which one a file
// is, and Office refuses a file whose content type doesn't match its extension. So a file saved
// under another extension gets that extension's content type here.
//
// Writan never runs macros. They are a part like any other, which the engines save unchanged.

import { zipEntries, zipText } from './zip'

const OOXML = 'application/vnd.openxmlformats-officedocument.'

interface OfficeType {
  kind: 'docx' | 'pptx' | 'xlsx'
  /** The main part's content type. */
  media: string
  /** Can hold macros. */
  macros?: boolean
  /** What a new document made from this template is. */
  makes?: string
}

const TYPES: Readonly<Record<string, OfficeType>> = {
  docx: { kind: 'docx', media: `${OOXML}wordprocessingml.document.main+xml` },
  dotx: { kind: 'docx', media: `${OOXML}wordprocessingml.template.main+xml`, makes: 'docx' },
  docm: { kind: 'docx', media: 'application/vnd.ms-word.document.macroEnabled.main+xml', macros: true },
  dotm: { kind: 'docx', media: 'application/vnd.ms-word.template.macroEnabledTemplate.main+xml', macros: true, makes: 'docm' },
  pptx: { kind: 'pptx', media: `${OOXML}presentationml.presentation.main+xml` },
  ppsx: { kind: 'pptx', media: `${OOXML}presentationml.slideshow.main+xml` },
  potx: { kind: 'pptx', media: `${OOXML}presentationml.template.main+xml`, makes: 'pptx' },
  pptm: { kind: 'pptx', media: 'application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml', macros: true },
  ppsm: { kind: 'pptx', media: 'application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml', macros: true },
  potm: { kind: 'pptx', media: 'application/vnd.ms-powerpoint.template.macroEnabled.main+xml', macros: true, makes: 'pptm' },
  xlsx: { kind: 'xlsx', media: `${OOXML}spreadsheetml.sheet.main+xml` },
  xltx: { kind: 'xlsx', media: `${OOXML}spreadsheetml.template.main+xml`, makes: 'xlsx' },
  xlsm: { kind: 'xlsx', media: 'application/vnd.ms-excel.sheet.macroEnabled.main+xml', macros: true },
  xltm: { kind: 'xlsx', media: 'application/vnd.ms-excel.template.macroEnabled.main+xml', macros: true, makes: 'xlsm' },
}

/**
 * Whether this is an Office file protected with a password: a compound file with the document
 * encrypted in it, as its list of names says. An old binary file (.ppt) is a compound file too.
 */
export function isProtected(bytes: Uint8Array): boolean {
  if (bytes.length < 512 || bytes[0] !== 0xd0 || bytes[1] !== 0xcf || bytes[2] !== 0x11 || bytes[3] !== 0xe0) return false
  // An entry is 128 bytes: a name in UTF-16, and 64 bytes in, how long the name is with its end.
  const name = [...'EncryptedPackage\0'].flatMap((c) => [c.charCodeAt(0), 0])
  for (let i = 512; i + 128 <= bytes.length; i += 128) {
    if (bytes[i] === name[0] && bytes[i + 64] === name.length && name.every((b, j) => bytes[i + j] === b)) return true
  }
  return false
}

const MACROS = /vbaProject|macrosheet/i
const CONTENT_TYPES = '[Content_Types].xml'

const extensionOf = (path: string) => /\.([^./\\]+)$/.exec(path)?.[1].toLowerCase() ?? ''
const typeOf = (ext: string): OfficeType | undefined => (Object.hasOwn(TYPES, ext) ? TYPES[ext] : undefined)

/** Whether opening this file makes a new document from it, as Office does with a template. */
export const isTemplate = (path: string) => !!typeOf(extensionOf(path))?.makes

async function contentTypes(bytes: Uint8Array): Promise<string | null> {
  const entry = zipEntries(bytes)?.find((e) => e.name === CONTENT_TYPES)
  return entry ? zipText(bytes, entry) : null
}

/** An extension's content type where it's an attribute's whole value. */
const mediaOf = (ext: string) => new RegExp(`(["'])${TYPES[ext].media.replace(/[.+]/g, '\\$&')}\\1`, 'i')

/** The extension whose type the content types name; null when they name none of them. */
function declared(types: string): string | null {
  return Object.keys(TYPES).find((ext) => mediaOf(ext).test(types)) ?? null
}

/** The extensions a document can be saved with: first its own (a template's is what it makes). */
function choices(own: string): string[] {
  const { kind, macros } = TYPES[own]
  return [own, ...Object.keys(TYPES).filter((ext) => ext !== own && TYPES[ext].kind === kind && !TYPES[ext].macros === !macros)]
}

/**
 * The extensions Save As offers for an Office document, the suggested one first: those of the file
 * at `path`, or without one, of what's in `bytes`. A file with macros is offered only types that
 * keep them. Null when neither says, as for a new document.
 */
export async function saveExtensions(path: string | null, bytes: Uint8Array | null): Promise<string[] | null> {
  const own = path ? extensionOf(path) : null
  if (own && typeOf(own)) return choices(own)
  const types = bytes && (await contentTypes(bytes))
  const found = types && declared(types)
  return found ? choices(TYPES[found].makes ?? found) : null
}

/**
 * An Office file's bytes as the type `path`'s extension names, every other part as it was. The same
 * bytes when they already are, which costs reading one small part. Refuses to put macros in a type
 * that can't hold them, to give a file a type it can't check, or to give one app's file another
 * app's type, unless this only saves the file at `path` again (`replaces`).
 */
export async function asFileType(bytes: Uint8Array, path: string, replaces = false): Promise<Uint8Array> {
  const ext = extensionOf(path)
  const wanted = typeOf(ext)
  if (!wanted) return bytes
  const types = await contentTypes(bytes)
  const found = types && declared(types)
  if (!found) {
    if (replaces) return bytes
    throw new Error(`Writan couldn’t check what type of file this is, so it wasn’t saved as .${ext}.`)
  }
  if (found === ext) return bytes
  if (TYPES[found].kind !== wanted.kind) {
    if (replaces) return bytes
    throw new Error(`This is a .${found} file, so it can’t be saved as .${ext}. Save it as .${choices(TYPES[found].makes ?? found)[0]}.`)
  }
  if (!wanted.macros && MACROS.test(types)) {
    if (replaces) return bytes
    throw new Error(`This file has macros, and a .${ext} file can’t hold them. Save it as .${choices(TYPES[found].makes ?? found)[0]} to keep them.`)
  }
  const { default: JSZip } = await import('jszip')
  const zip = await JSZip.loadAsync(bytes)
  zip.file(CONTENT_TYPES, types.replace(mediaOf(found), `$1${wanted.media}$1`))
  return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
}

/** Whether these bytes have macros that a file at `path` can't hold, going by its extension. */
export async function losesMacros(bytes: Uint8Array, path: string): Promise<boolean> {
  const wanted = typeOf(extensionOf(path))
  return !!wanted && !wanted.macros && MACROS.test((await contentTypes(bytes)) ?? '')
}

/** A copy of a document to hand out, and the extension that fits it: a template's is a document. */
export async function ownCopy(bytes: Uint8Array, fallback: string): Promise<{ bytes: Uint8Array; ext: string }> {
  const ext = (await saveExtensions(null, bytes))?.[0]
  return ext ? { bytes: await asFileType(bytes, `copy.${ext}`), ext } : { bytes, ext: fallback }
}
