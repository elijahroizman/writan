import { filesKeptOut, isFileKeptOut } from '../state/keptOut'
import { sameFile } from './platform'

/** Whether a path that an agent gave is of a file agents are kept out of, also written another way or through a link. */
export async function leadsToKeptOut(path: string): Promise<boolean> {
  if (isFileKeptOut(path)) return true
  // One on a drive that's away takes long to answer, and an agent can't read it from there either.
  const late = new Promise<false>((r) => setTimeout(r, 3000, false))
  const same = filesKeptOut().map((file) => Promise.race([sameFile(path, file).catch(() => false), late]))
  return (await Promise.all(same)).includes(true)
}
