// While someone stops sharing, closes a shared tab or quits: the others' last changes are on their
// way, for a few seconds at most (`collect` in session.ts). Says whose, and lets the person go on
// without them.

import { Button, Modal, Spinner } from '../components/ui'
import { collabRuntime, useCollecting } from './state'

const list = (names: string[]) => (names.length < 2 ? names[0] : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`)

export function Collecting() {
  const tabs = Object.entries(useCollecting())
  if (!tabs.length) return null
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={() => collabRuntime.skipCollecting()}>
      <div className="dialog" role="alertdialog" aria-modal="true" aria-labelledby="collecting-title">
        <div className="dialog-text">
          <h2 id="collecting-title">
            <Spinner size={14} /> {tabs.some(([, { names }]) => names.length) ? 'Getting the last changes' : 'Sending your last changes'}
          </h2>
          {tabs.map(([id, { title, names }]) => (
            <p key={id}>{`${names.length ? `Waiting for ${list(names)} to finish sending changes to “${title}”.` : `Sending what you changed in “${title}” to the others.`} It goes on without them after 15 seconds at most.`}</p>
          ))}
        </div>
        <div className="dialog-actions">
          <Button onClick={() => collabRuntime.skipCollecting()}>Don’t Wait</Button>
        </div>
      </div>
    </Modal>
  )
}
