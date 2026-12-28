// The workbook's names for ranges and formulas: what each stands for, and whether it's for all of the workbook or one sheet.

import { Plus, Trash2 } from 'lucide-react'
import { useMemo, useRef, useState } from 'react'
import { Button, Hint, IconButton, Modal, SelectField, TextField } from '../../components/ui'
import type { DefinedName, SheetsEngine } from '../../engine/sheets/engine'
import { useEngineSelector } from '../../engine/selector'
import { a1 } from '../../engine/sheets/formula'

const keyOf = (n: DefinedName) => `${n.sheet} ${n.name}`

export default function NamesDialog({ engine, onClose }: { engine: SheetsEngine; onClose: () => void }) {
  // Read again as others change them, or move the sheets they're for.
  const { list, sheets } = useEngineSelector(engine, (e) => ({ list: e.doc.definedNames(), sheets: JSON.stringify(e.sheets.map((s) => s.name)) }), { list: '[]', sheets: '[]' })
  const names = useMemo(() => JSON.parse(list) as DefinedName[], [list])
  /** One that isn't made yet. */
  const [fresh, setFresh] = useState<DefinedName | null>(null)
  const [wrong, setWrong] = useState('')
  const { r0, c0, r1, c1 } = engine.range
  /** The fields with something typed that wasn't taken, which stays to be put right. */
  const refused = useRef(new Set<string>())
  const change = (was: DefinedName | null, to: DefinedName | null) => {
    const why = engine.changeName(was, to)
    setWrong(why ?? '')
    if (!why && was && !to) for (const k of ['name', 'refers']) refused.current.delete(`${keyOf(was)} ${k}`)
    return !why
  }
  const make = () => fresh && change(null, fresh) && setFresh(null)
  // A field takes what's in it as it's left, which pressing Done does first.
  const done = () => {
    const held = names.some((n) => ['name', 'refers'].some((k) => refused.current.has(`${keyOf(n)} ${k}`)))
    if (held) setWrong((why) => why || 'A name here still has something that can’t be used. Change it, or delete the name.')
    else if (!fresh?.name || change(null, fresh)) onClose()
  }
  const scopes = [{ value: '', label: 'Workbook' }, ...(JSON.parse(sheets) as string[]).map((label, i) => ({ value: String(i), label }))]
  const row = (n: DefinedName, key: string, set: (to: DefinedName) => unknown, remove: () => void, isNew = false) => {
    // One there is changes once its field is left, and a new one when it's added.
    const field = (label: string, k: 'name' | 'refers', autoFocus = false) => {
      const id = `${key} ${k}`
      return (
        <TextField
          key={`${key} ${k} ${isNew ? '' : n[k]}`}
          aria-label={label}
          placeholder={label}
          autoFocus={autoFocus}
          defaultValue={n[k]}
          onChange={(e) => (isNew ? set({ ...n, [k]: e.currentTarget.value }) : refused.current.delete(id))}
          onBlur={isNew ? undefined : (e) => e.currentTarget.value !== n[k] && !set({ ...n, [k]: e.currentTarget.value }) && refused.current.add(id)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter') return
            if (isNew) make()
            else e.currentTarget.blur()
          }}
        />
      )
    }
    return (
      <div className="sort-level name-row" key={key} role="group" aria-label={n.name || 'New name'}>
        {field('Name', 'name', isNew)}
        {field('Refers to', 'refers')}
        <SelectField value={n.sheet === null ? '' : String(n.sheet)} options={scopes} disabled={!isNew} onChange={(v) => set({ ...n, sheet: v === '' ? null : Number(v) })} />
        <IconButton label="Delete name" onClick={remove}>
          <Trash2 size={15} />
        </IconButton>
      </div>
    )
  }
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div className="sort-dialog names-dialog" role="dialog" aria-modal="true" aria-label="Names" onKeyDown={(e) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}>
        <h2>Names</h2>
        <div className="names-list">
          {names.map((n) => row(n, keyOf(n), (to) => change(n, to), () => change(n, null)))}
          {fresh && row(fresh, 'new', setFresh, () => (setFresh(null), setWrong('')), true)}
          {!names.length && !fresh && <Hint as="p">A name can stand for a range in formulas, like =SUM(Sales).</Hint>}
        </div>
        {wrong && <Hint as="p">{wrong}</Hint>}
        <div className="filter-buttons">
          <Button onClick={() => (fresh ? make() : setFresh({ name: '', sheet: null, refers: `=${a1([r0, c0], [r1, c1])}` }))}>
            <Plus size={14} /> {fresh ? 'Add' : 'Add name'}
          </Button>
          <Button variant="primary" onClick={done}>
            Done
          </Button>
        </div>
      </div>
    </Modal>
  )
}
