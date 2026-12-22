// After Writan started: goes on sharing the documents that are open again, and asks about paused
// ones that are too old to keep without asking (src-tauri/src/collab/paused.rs, `at_launch`).

import { showDialog } from '../lib/dialogs'
import { basename, showError } from '../lib/platform'
import { useWorkspace, wakeTab } from '../state/workspace'

interface AtLaunch {
  /** The files of the documents that go on when they're open again. */
  paths: string[]
  /** `name` and `path` only for one that can be read. */
  old: { folder: string; name: string | null; path: string | null }[]
}

export async function pausedAtLaunch(): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  const found = await invoke<AtLaunch | null>('collab_at_launch')
  if (!found) return
  // A tab loads once someone looks at it, and the others in its document wait for that.
  for (const tab of useWorkspace.getState().tabs) if (tab.path && found.paths.includes(tab.path)) wakeTab(tab.id)
  for (const { folder, name, path } of found.old) {
    const choice = await showDialog({
      kind: 'warning',
      title: name ? `Delete the shared version of “${name}”?` : 'Delete a shared document Writan can’t read?',
      message: name
        ? `You shared it, and haven’t opened it for two weeks or more. It has changes that aren’t in the file${path && basename(path) !== name ? ` (now “${basename(path)}”)` : ''}. To see them, keep it and open the file. After you delete it, people you shared it with can’t come back without a new code.`
        : 'What Writan kept of a document you shared two weeks ago or more is damaged. It may hold changes that aren’t in the document’s file.',
      buttons: [
        { label: 'Delete', value: 'delete', danger: true },
        { label: 'Keep', value: 'keep', primary: true },
      ],
      // Asked again at the next launch.
      cancelValue: 'later',
    })
    if (choice !== 'later') await invoke('collab_old_done', { folder, delete: choice === 'delete' }).catch((err) => showError(String(err)))
  }
}
