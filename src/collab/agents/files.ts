// Opening, making and saving documents for an agent. Only an agent on this computer may name a
// path: one elsewhere on the network could otherwise read or write the person's files. An agent
// on a computer this one opens files from (lib/remote.ts) names paths on that computer, and only
// when that computer says the agent is on it.

import { KINDS, kindFromPath } from '../../lib/kinds'
import { savedAs } from '../../lib/oldFormats'
import { pathExists, sameFile } from '../../lib/platform'
import { machineName, onMachine, parseRemotePath, remotePath } from '../../lib/remote'
import { filesKeptOut, isFileKeptOut } from '../../state/keptOut'
import { getEditor, tabOpenedFrom, useWorkspace, wakeTab } from '../../state/workspace'
import { type Args, doc, KEPT_OUT, str, type Tool, ToolError } from './common'

const KIND_NAMES = { docx: 'Word document', pptx: 'presentation', xlsx: 'workbook' } as const
type Kind = keyof typeof KIND_NAMES

export const FILE_TOOLS: Tool[] = [
  {
    name: 'open_document',
    description:
      'Opens a file, or a new empty document, in a Writan tab the person sees, and returns its id.',
    inputSchema: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'An absolute path. Agents on this computer only.' },
        new: { type: 'string', enum: ['docx', 'pptx', 'xlsx'], description: 'An empty one of this kind.' },
      },
    },
  },
  {
    name: 'save_document',
    description:
      'Saves a document to its file, or to `path`. Agents on this computer only. A document someone else shared is theirs to save. Save when your person asks, or after you made a new document for them.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        path: { type: 'string', description: 'A new absolute path, which becomes its file. Agents on this computer only.' },
      },
      required: ['document'],
    },
  },
]

const isAbsolute = (p: string) => p.startsWith('/') || /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('\\\\')

/**
 * open_document. `documents` lists what agents can work on, to say whether the new tab is one.
 * `agent.machine` is the other computer the agent is on, if it isn't this one; the tabs it opens
 * go in `agent.opened`.
 */
export async function openDocument(
  args: Args,
  local: boolean,
  documents: () => { document: string; title: string }[],
  agent: { machine: string | null; opened: Set<string> } = { machine: null, opened: new Set() },
): Promise<string> {
  const asked = str(args, 'path')?.trim()
  const kind = str(args, 'new')
  const workspace = useWorkspace.getState()
  if (kind !== undefined) {
    if (!(kind in KIND_NAMES)) throw new ToolError('`new` is "docx", "pptx" or "xlsx".')
    const before = new Set(workspace.tabs.map((t) => t.id))
    workspace.newDocument(kind)
    const tab = useWorkspace.getState().tabs.find((t) => !before.has(t.id))
    if (!tab) throw new ToolError('Writan couldn’t make the document.')
    agent.opened.add(tab.id)
    return `Opened a new ${KIND_NAMES[kind as Kind]}, “${tab.title}”, as document: "${tab.id}". It has no file yet; save_document with a path saves it.`
  }
  if (!asked) throw new ToolError('Give a `path` to open, or `new` for an empty document.')
  if (!local) throw new ToolError('Only an agent on this computer can open files. Ask the person to open it.')
  if (!isAbsolute(asked)) throw new ToolError('Give the file’s full path.')
  const path = agent.machine ? remotePath(agent.machine, asked) : asked
  const k = kindFromPath(path)
  if (k !== 'docx' && k !== 'pptx' && k !== 'xlsx') throw new ToolError('Agents work on Word documents, presentations and workbooks (.docx, .pptx, .xlsx).')
  if (!(await pathExists(path))) throw new ToolError(`There’s no file at ${asked}.`)
  if (await leadsToKeptOut(path)) throw new ToolError(KEPT_OUT)
  await workspace.openPaths([path])
  const tab = tabOpenedFrom(path)
  if (!tab) throw new ToolError(`Writan couldn’t open ${asked}.`)
  agent.opened.add(tab.id)
  const listed = documents().some((d) => d.document === tab.id)
  const fresh = tab.path ? '' : ' It’s a new document made from that template, with no file yet; save_document with a path saves it.'
  return listed ? `Opened “${tab.title}” as document: "${tab.id}".${fresh}` : `Opened “${tab.title}”, but you can’t work on it while it follows someone else’s shared document.`
}

/** Whether a path is of a file agents are kept out of, also written another way or through a link. */
async function leadsToKeptOut(path: string): Promise<boolean> {
  if (isFileKeptOut(path)) return true
  return (await Promise.all(filesKeptOut().map((kept) => sameFile(path, kept).catch(() => false)))).includes(true)
}

/** save_document, once the agent's changes have reached the tab. `machine` is the other computer
 * the agent is on, if it isn't this one: it saves only to files on that computer. */
export async function saveDocument(tabId: string, role: 'sharing' | 'joined' | 'open', args: Args, local: boolean, machine: string | null = null): Promise<string> {
  if (!local) throw new ToolError('Only an agent on this computer can save. Ask the person to save it.')
  if (role === 'joined') throw new ToolError('Someone else shared this document: it’s their file, and they save it. Your changes are already with them.')
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab) throw new ToolError('The document isn’t open any more.')
  const asked = str(args, 'path')?.trim()
  if (asked && !isAbsolute(asked)) throw new ToolError('Give the full path to save to.')
  const path = asked && machine ? remotePath(machine, asked) : asked
  if (machine && !path && !onMachine(tab.path, machine)) throw new ToolError(`Give a \`path\` on ${machineName(machine)} to save it to.`)
  if (path) {
    if (kindFromPath(path) !== tab.kind || savedAs(path)) throw new ToolError(`Save a ${KIND_NAMES[tab.kind as Kind] ?? 'document'} as .${KINDS[tab.kind].extensions[0]}.`)
    if (path !== tab.path && (await pathExists(path))) throw new ToolError(`${asked} already exists. Pick a new name; Writan doesn’t let agents write over files.`)
  } else if (!tab.path) {
    throw new ToolError('It has no file yet. Give a `path` to save it to.')
  }
  // A tab nobody has looked at yet has no editor to save from.
  if (!getEditor(tabId)) wakeTab(tabId)
  for (let i = 0; i < 600 && !getEditor(tabId); i++) await new Promise((r) => setTimeout(r, 25))
  if (!getEditor(tabId)) throw new ToolError('The document didn’t open in time to save it.')
  let ok: boolean
  try {
    ok = await useWorkspace.getState().save(tabId, { ...(path ? { to: path } : {}), quiet: true })
  } catch (err) {
    throw new ToolError(String((err as Error)?.message ?? err))
  }
  if (!ok) throw new ToolError('It wasn’t saved.')
  const now = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const saved = now?.path ?? path ?? tab.path ?? ''
  // An agent on another computer reads its own path back.
  return `Saved to ${machine ? (parseRemotePath(saved)?.path ?? saved) : saved}.`
}
