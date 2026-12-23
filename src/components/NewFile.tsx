import './new-file.css'
import { X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useNewFile } from '../state/modals'
import { enabledKinds, usePlugins } from '../state/plugins'
import { useWorkspace } from '../state/workspace'
import { cancelWarm, scheduleWarm, warmEditor } from './editorLoader'
import { Button, IconButton, Kbd, KindIcon, Modal } from './ui'

export { useNewFile }

/**
 * ⌘N: pick the kind of file to create, and optionally its name. Arrows and return, or the
 * number beside a kind (while the list has the focus). The file stays unsaved until it's saved.
 */
export function NewFilePicker() {
  const enabled = usePlugins((s) => s.enabled)
  const items = enabledKinds(enabled)
    .filter((k) => k.create)
    .map((k) => ({ id: k.id, title: k.create!.title, hint: k.create!.hint, ext: k.extensions[0], untitled: k.untitled }))
  const [index, setIndex] = useState(0)
  const [name, setName] = useState('')
  const list = useRef<HTMLDivElement>(null)
  const close = () => useNewFile.getState().setOpen(false)
  const create = (item: (typeof items)[number] | undefined, title: string) => {
    if (!item) return
    close()
    useWorkspace.getState().newDocument(item.id)
    const named = title.trim()
    if (!named) return
    // The new tab is the active one; it takes the name, which Save then suggests.
    const id = useWorkspace.getState().activeId
    useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === id ? { ...t, title: named } : t)) }))
  }

  useEffect(() => {
    list.current?.focus()
  }, [])

  const selected = items[index]
  useEffect(() => {
    if (!selected) return
    scheduleWarm(selected.id, 100)
    return cancelWarm
  }, [selected?.id])

  const stateRef = useRef({ items, index, name })
  stateRef.current = { items, index, name }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const { items: listItems, index: idx, name: title } = stateRef.current
      const typing = e.target instanceof HTMLInputElement
      const at = Number(e.key)
      if (e.key === 'Escape') close()
      else if (e.key === 'ArrowDown') setIndex((i) => (i + 1) % listItems.length)
      else if (e.key === 'ArrowUp') setIndex((i) => (i - 1 + listItems.length) % listItems.length)
      else if (e.key === 'Enter' && !(e.target instanceof HTMLButtonElement && !e.target.closest('.new-file-list'))) create(listItems[idx], title)
      else if (!typing && at >= 1 && at <= Math.min(9, listItems.length) && !e.metaKey && !e.ctrlKey) create(listItems[at - 1], title)
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  return (
    <Modal placement="top" dim="light" layer="picker" onClose={close}>
      <div className="new-file" role="dialog" aria-modal="true" aria-labelledby="new-file-title">
        <div className="new-file-head">
          <h2 id="new-file-title">New file</h2>
          <IconButton label="Close (Esc)" onClick={close}>
            <X size={15} />
          </IconButton>
        </div>
        <div className="new-file-list" role="listbox" aria-label="Kind" tabIndex={0} ref={list} aria-activedescendant={selected ? `new-${selected.id}` : undefined}>
          {items.map((k, i) => (
            <button
              key={k.id}
              id={`new-${k.id}`}
              type="button"
              role="option"
              // The arrow keys choose, and Enter makes what they chose, so Tab stops at the list.
              tabIndex={-1}
              aria-selected={i === index}
              aria-label={k.title}
              title={k.hint}
              className={`new-file-item ${i === index ? 'on' : ''}`}
              onMouseEnter={() => setIndex(i)}
              onPointerDown={() => warmEditor(k.id)}
              onClick={() => create(k, name)}
            >
              <span className="new-file-icon">
                <KindIcon kind={k.id} size={15} />
              </span>
              <span className="new-file-name">{newName(k.title)}</span>
              <span className="new-file-ext">.{k.ext}</span>
              {i < 9 && <Kbd keys={String(i + 1)} />}
            </button>
          ))}
        </div>
        <label className="new-file-field">
          <input value={name} placeholder={selected?.untitled ?? 'Untitled'} aria-label="Name" spellCheck={false} onChange={(e) => setName(e.currentTarget.value)} />
          {selected && <span className="new-file-suffix">.{selected.ext}</span>}
        </label>
        <div className="new-file-foot">
          <Button variant="quiet" onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" onClick={() => create(selected, name)}>
            Create
          </Button>
        </div>
      </div>
    </Modal>
  )
}

/** “New document” in the list of kinds: “Document”. */
function newName(title: string) {
  const rest = title.replace(/^New\s+/i, '')
  return rest.charAt(0).toUpperCase() + rest.slice(1)
}
