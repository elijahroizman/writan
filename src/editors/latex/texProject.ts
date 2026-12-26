// A LaTeX document made of several files (context.tex): which one is compiled for a tab, the
// labels and citations in all of them, and whether one changed. The looking is done natively, in
// src-tauri/src/tex/project.rs. A document in one file doesn't need it.
import { invoke } from '@tauri-apps/api/core'
import { stripExtension } from '../../lib/kinds'
import { basename, dirname, readFile } from '../../lib/platform'
import { isRemotePath } from '../../lib/remote'
import { autosaveHooks, useWorkspace } from '../../state/workspace'
import type { TexProject, TexService } from './types'

const DOCUMENT = /^[^%\n]*\\begin\s*\{document\}/m
const MAGIC_ROOT = /^\s*%\s*!\s*TEX\s+root\s*=/im
const OTHER_FILES = /\\(?:input|include|subfile|import|subimport|bibliography|addbibresource|addglobalbib)\b|\{subfiles\}/

/** The tab's file, where TeX and its neighbours are too. */
function localPath(tabId: string): string | null {
  const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
  return path && !path.startsWith('browser:') && !isRemotePath(path) ? path : null
}

/** `path` from `dir`, as TeX's log writes it. */
function relativeTo(dir: string, path: string) {
  const from = dir.split(/[\\/]/)
  const to = path.split(/[\\/]/)
  let same = 0
  while (same < from.length && from[same] === to[same]) same++
  return [...from.slice(same).map(() => '..'), ...to.slice(same)].join('/')
}

export function projectService(tabId: string): Pick<TexService, 'project' | 'symbols' | 'stale' | 'unsaved'> {
  /** What TeX reads from disk for the tab's document. */
  let files = new Set<string>()
  let unsaved: string[] = []
  /** Saves the document's open files that autosave covers, and notes the ones it doesn't. True if it saved any. */
  async function saveOpen(): Promise<boolean> {
    const dirty = () => useWorkspace.getState().tabs.filter((t) => t.dirty && t.path && files.has(t.path))
    const saved = await Promise.all(dirty().map((t) => autosaveHooks.flush(t.id)))
    unsaved = dirty().map((t) => basename(t.path!))
    return saved.includes(true)
  }
  return {
    async project(text): Promise<TexProject | null> {
      const path = localPath(tabId)
      files = new Set()
      unsaved = []
      if (!path || (DOCUMENT.test(text) && !MAGIC_ROOT.test(text) && !OTHER_FILES.test(text))) return null
      const look = async () => {
        const found = await invoke<{ root: string | null; files: string[] } | null>('tex_project', { path, source: text }).catch(() => null)
        files = new Set(found?.files)
        return found
      }
      let found = await look()
      // A file just saved may bring in others.
      for (let n = 0; n < 5 && (await saveOpen()); n++) found = await look()
      if (!found) return null
      if (!found.root) return null
      return {
        path: found.root,
        title: stripExtension(basename(found.root)),
        text: new TextDecoder().decode(await readFile(found.root)),
        file: relativeTo(dirname(found.root), path),
      }
    },
    unsaved: () => unsaved,
    async symbols(text) {
      const path = localPath(tabId)
      if (!path || (DOCUMENT.test(text) && !OTHER_FILES.test(text))) return null
      return invoke<Awaited<ReturnType<NonNullable<TexService['symbols']>>>>('tex_symbols', { path, source: text }).catch(() => null)
    },
    async stale() {
      if (!localPath(tabId)) return false
      await saveOpen()
      return !!(await invoke<boolean>('tex_stale', { key: tabId }).catch(() => false))
    },
  }
}
