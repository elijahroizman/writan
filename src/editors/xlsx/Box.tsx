import type { ReactNode } from 'react'
import { Dialog } from '../../components/Dialog'

/** A dialog over a sheet, which closes before `onOk`, or with `stays` leaves that to it. */
export function Box({ title, ok, ready, stays, onOk, onClose, more, children }: { title: string; ok: string; ready?: boolean; stays?: boolean; onOk: () => void; onClose: () => void; more?: ReactNode; children: ReactNode }) {
  const save = () => {
    if (!stays) onClose()
    onOk()
  }
  return (
    <Dialog title={title} save={ok} ready={ready} more={more} ownKeys onClose={onClose} onSave={save}>
      {children}
    </Dialog>
  )
}
