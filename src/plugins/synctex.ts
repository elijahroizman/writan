import { invoke } from '@tauri-apps/api/core'
import { create } from 'zustand'
import { kindFromPath } from '../lib/kinds'
import { joinPath } from '../lib/platform'
import { useWorkspace } from '../state/workspace'
import { pluginForKind } from './catalog'

export interface PdfPoint {
  page: number
  x: number
  y: number
}

interface Source {
  path: string | null
  line: number
}

interface Build {
  job: string
  dir: string | null
}

// Only PDFs currently on display have a usable SyncTeX file. The next compile
// replaces that file even when it fails and the old preview stays on screen.
const builds = new Map<string, Build>()
let lastInput: { id: string; path: string } | null = null
export function setTexBuild(id: string, build: Build | null) {
  if (build) builds.set(id, build)
  else {
    builds.delete(id)
    if (lastInput?.id === id) lastInput = null
  }
}

// A newly opened input needs to finish loading its editor before it can jump.
type Jump = { id: string; line: number; included: boolean } | { id: string; point: PdfPoint }
export const useTexJump = create<{ jump: Jump | null }>(() => ({ jump: null }))

async function lookup<T>(id: string, build: Build, query: PdfPoint | Source) {
  const { job, dir } = build
  const result = await invoke<T | null>('tex_sync', { key: id, job, dir, query }).catch(() => null)
  return builds.get(id) === build ? result : null
}

export async function showSource(id: string, point: PdfPoint) {
  const build = builds.get(id)
  if (!build) return
  const source = await lookup<Source>(id, build, point)
  if (!source || useWorkspace.getState().activeId !== id) return
  if (source.path) await showInput(id, source.path, source.line)
  else useTexJump.setState({ jump: { id, line: source.line, included: false } })
}

/** Opens a file the document in tab `id` includes, at a line. */
async function showInput(id: string, path: string, line: number) {
  await useWorkspace.getState().openPaths([path])
  const { tabs, activeId } = useWorkspace.getState()
  const tab = tabs.find((t) => t.id === activeId && t.path === path)
  if (!tab) return false
  lastInput = { id, path }
  useTexJump.setState({ jump: { id: tab.id, line, included: true } })
  return true
}

/** The log names a document's own files from its folder, `dir`, and TeX's by their full path. */
export const inputPath = (dir: string, file: string) => (/^([\\/]|[A-Za-z]:)/.test(file) ? file : joinPath(dir, file))

/** Opens the file an error is in. */
export async function openInput(id: string, dir: string, file: string, line: number) {
  const path = inputPath(dir, file)
  // An absolute path outside the folder is one of TeX's own (`tikz.code.tex`), not to be edited.
  if (path === file && !/^[\\/]/.test(file.startsWith(dir) ? file.slice(dir.length) : '')) return false
  const kind = kindFromPath(path)
  if (!kind || pluginForKind(kind).id !== 'latex') return false
  return showInput(id, path, line)
}

export async function showInPdf(id: string, line: number) {
  const path = useWorkspace.getState().tabs.find((t) => t.id === id)?.path
  // An input can be open independently, or have its own preview. Prefer the
  // document we just came from, then this tab, then other open project PDFs.
  const rank = (key: string) => lastInput?.id === key && lastInput.path === path ? 0 : key === id ? 1 : 2
  for (const [key, build] of [...builds].sort(([a], [b]) => rank(a) - rank(b))) {
    if (key !== id && (!path || !build.dir || !path.startsWith(build.dir))) continue
    const input = key === id ? null : path ?? null
    const point = await lookup<PdfPoint>(key, build, { path: input, line })
    if (useWorkspace.getState().activeId !== id) return false
    if (!point) continue
    useWorkspace.getState().activate(key)
    useTexJump.setState({ jump: { id: key, point } })
    return true
  }
  return false
}
