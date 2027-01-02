import { filesKeptOut, isFileKeptOut } from '../state/keptOut'
import { sameFile } from './platform'

/** The file agents are kept out of that `path` leads to, also written another way or through a link. */
export async function keptOutFile(path: string): Promise<string | undefined> {
  if (isFileKeptOut(path)) return path
  const files = filesKeptOut()
  const same = await Promise.all(files.map((file) => sameFile(path, file).catch(() => false)))
  return files[same.indexOf(true)]
}
