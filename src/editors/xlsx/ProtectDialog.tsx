// Protecting a sheet: Excel's list of what it still allows, and an optional password. Taking a protection with a password
// off asks for that.

import { useState } from 'react'
import { Checkbox, Hint, TextField } from '../../components/ui'
import type { SheetPart, SheetsEngine } from '../../engine/sheets/engine'
import { base64ToBytes, bytesToBase64 } from '../../lib/base64'
import { Box } from './PivotDialogs'

/** In Excel's order. */
const PARTS: [SheetPart, string][] = [
  ['selectLockedCells', 'Select locked cells'],
  ['selectUnlockedCells', 'Select unlocked cells'],
  ['formatCells', 'Format cells'],
  ['formatColumns', 'Format columns'],
  ['formatRows', 'Format rows'],
  ['insertColumns', 'Insert columns'],
  ['insertRows', 'Insert rows'],
  ['insertHyperlinks', 'Insert links'],
  ['deleteColumns', 'Delete columns'],
  ['deleteRows', 'Delete rows'],
  ['sort', 'Sort'],
  ['autoFilter', 'Use filters'],
  ['pivotTables', 'Use PivotTables'],
  ['objects', 'Edit objects'],
  ['scenarios', 'Edit scenarios'],
]
/** What Excel hashes a password with, and how often. */
const ALGORITHM = 'SHA-512'
const TIMES = 100_000

/** Whether `password` is the one that takes a sheet's protection off. */
async function isPassword(engine: SheetsEngine, sheet: number, password: string): Promise<boolean> {
  const { restrictionHash } = await import('../../engine/crypt/client')
  const check = JSON.parse(engine.doc.passwordCheck(sheet) ?? 'null') as { algorithm: string; hash: string; salt: string; spins: number; older: string } | null
  if (!check) return true
  if (check.hash) {
    const hash = await restrictionHash(password, base64ToBytes(check.salt), check.algorithm, check.spins, true)
    return !!hash && bytesToBase64(hash) === check.hash
  }
  const older = await restrictionHash(password, new Uint8Array(), '', 0, true)
  return !!older && parseInt(check.older, 16) === older[0] * 256 + older[1]
}

export default function ProtectDialog({ engine, sheet, onClose }: { engine: SheetsEngine; sheet: number; onClose: () => void }) {
  const [on] = useState(() => !engine.protectionOf(sheet))
  // Someone it's shared with can change this meanwhile, or move the sheet.
  const state = () => [engine.sheets[sheet]?.name, engine.doc.protection(sheet), engine.doc.passwordCheck(sheet)].join()
  const [was] = useState(state)
  const [allows, setAllows] = useState<SheetPart[]>(['selectLockedCells', 'selectUnlockedCells'])
  const [password, setPassword] = useState('')
  const [again, setAgain] = useState('')
  const [wrong, setWrong] = useState('')
  const [busy, setBusy] = useState(false)
  const typing = (set: (text: string) => void) => (e: React.ChangeEvent<HTMLInputElement>) => (set(e.currentTarget.value), setWrong(''))

  // As in Excel, whoever can select locked cells can select the others.
  const pick = (part: SheetPart, to: boolean) => {
    const parts: SheetPart[] = to ? (part === 'selectLockedCells' ? [part, 'selectUnlockedCells'] : [part]) : part === 'selectUnlockedCells' ? [part, 'selectLockedCells'] : [part]
    setAllows([...allows.filter((a) => !parts.includes(a)), ...(to ? parts : [])])
  }

  const save = async () => {
    if (on && password !== again) return setWrong('The two passwords aren’t the same.')
    setBusy(true)
    try {
      if (!on && !(await isPassword(engine, sheet, password))) return setWrong('That isn’t the password.')
      const salt = crypto.getRandomValues(new Uint8Array(16))
      const hash = on && password ? await (await import('../../engine/crypt/client')).restrictionHash(password, salt, ALGORITHM, TIMES, true) : null
      if (engine.disposed) return
      if (state() !== was) return setWrong('Someone changed the sheet meanwhile. Close this and look again.')
      engine.run({ cmd: 'protect', sheet, draft: { on, allows, ...(hash ? { hash: bytesToBase64(hash), salt: bytesToBase64(salt), spins: TIMES } : {}) } })
      onClose()
    } catch {
      setWrong('Writan couldn’t work with that password. Try again.')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Box stays title={on ? 'Protect sheet' : 'Unprotect sheet'} ok={on ? 'Protect' : 'Unprotect'} ready={!busy && (on || !!password)} onOk={() => void save()} onClose={onClose}>
      <TextField type="password" label={on ? 'Password (optional)' : 'Password'} autoFocus autoComplete={on ? 'new-password' : 'off'} maxLength={255} value={password} onChange={typing(setPassword)} />
      {on && password && <TextField type="password" label="Type it again" autoComplete="new-password" maxLength={255} value={again} onChange={typing(setAgain)} />}
      {on && (
        <>
          <span className="field-caption">People can still</span>
          <div className="grid-2">
            {PARTS.map(([part, label]) => (
              <Checkbox key={part} label={label} checked={allows.includes(part)} onChange={(to) => pick(part, to)} />
            ))}
          </div>
          <Hint as="p">Excel and Writan hold people to this. The file isn’t encrypted, so other apps may not.</Hint>
        </>
      )}
      {wrong && <Hint as="p">{wrong}</Hint>}
    </Box>
  )
}
