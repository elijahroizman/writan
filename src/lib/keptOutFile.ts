import { copyKeptOut, filesKeptOut, isFileKeptOut, letAgentsIn, sameNamed } from '../state/keptOut'
import type { DocTab } from '../state/workspace'
import { sameFile } from './platform'

/** Those of `files` that are the one at `path`. One on a drive that's away takes long to answer, and can't be read from there either. */
async function same(path: string, files: string[]): Promise<string[]> {
  const late = new Promise<false>((r) => setTimeout(r, 3000, false))
  const are = await Promise.all(files.map((file) => Promise.race([sameFile(path, file).catch(() => false), late])))
  return files.filter((_, i) => are[i])
}

/** The person opens the file at `path`. Its path can be another than it had before, as on a mapped drive or in a folder
 * that's a link: a dialog gives it as it was clicked, and the system as it is. Only files of that name are asked about. */
export async function findKeptOut(path: string) {
  if (isFileKeptOut(path)) return
  for (const file of await same(path, sameNamed(path, filesKeptOut()))) copyKeptOut({ file }, { file: path })
}

/** The person's choices in order, and the last for each path: an earlier one can still be waiting for a drive. */
let choices = 0
const lastChoice = new Map<string, number>()

/** The person let agents into the file at `path` or didn't, and it's the same under its other paths. */
export async function alsoElsewhere(path: string, on: boolean, tabs: () => DocTab[], sessionOf: (tabId: string) => string | undefined) {
  const choice = ++choices
  lastChoice.set(path, choice)
  const open = tabs().flatMap((t) => t.path ?? [])
  const files = await same(path, sameNamed(path, [...new Set([...open, ...(on ? filesKeptOut() : [])])]))
  if (lastChoice.get(path) !== choice || isFileKeptOut(path) === on) return
  for (const file of files) {
    if ((lastChoice.get(file) ?? 0) > choice) continue
    letAgentsIn(tabs().find((t) => t.path === file) ?? { id: '', path: file }, on, tabs(), sessionOf)
  }
}

/** Whether a path that an agent gave is of a file agents are kept out of, also written another way or through a link. */
export async function leadsToKeptOut(path: string): Promise<boolean> {
  if (isFileKeptOut(path)) return true
  return (await same(path, filesKeptOut())).length > 0
}
