// What a tab shows instead of its editor while its Office file is protected with a password that
// Writan doesn't have (lib/protection.ts).

import { useEffect, useState } from 'react'
import { documentWaiting } from '../lib/analytics/documents'
import { unlockTab } from '../lib/protection'
import type { DocTab } from '../state/workspace'
import { PasswordPrompt } from './PasswordPrompt'
import { CenterState } from './ui'

const WHAT: Record<string, string> = { docx: 'document', pptx: 'presentation', xlsx: 'workbook' }

export function LockedTab({ tab, active }: { tab: DocTab; active: boolean }) {
  const [state, setState] = useState<'trying' | 'asking' | 'checking' | 'wrong' | Error>('trying')
  // Its editor takes this one's place once it's unlocked.
  const open = (password?: string) =>
    unlockTab(tab.id, password).then(
      (ok) => {
        if (ok) return
        documentWaiting(tab.id)
        setState(password === undefined ? 'asking' : 'wrong')
      },
      (err) => setState(err instanceof Error ? err : new Error(String(err))),
    )
  // A file that was only read again may still have the password it had.
  useEffect(() => {
    void open()
    // From before it had a password, if another app gave it one.
    if (tab.path) void import('../lib/previews/store').then((m) => m.forgetPreviews([tab.path!])).catch(() => {})
  }, [])

  // Shown as any file that can't be opened (EditorBoundary).
  if (state instanceof Error) throw state
  if (state === 'trying') return <CenterState spinner />
  return (
    <PasswordPrompt
      what={WHAT[tab.kind] ?? 'file'}
      name={tab.title}
      active={active}
      retry={state === 'wrong'}
      busy={state === 'checking'}
      onSubmit={(password) => {
        setState('checking')
        void open(password)
      }}
    />
  )
}
