import { RotateCcw } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { hasOpenModal } from '../lib/editorFocus'
import { kindFromPath } from '../lib/kinds'
import { clearGroup, documentKey, groupOf, leftOut, reconcileGroups, sameScope, setGroup, useDocumentGroups } from '../state/documentGroups'
import { useHaiku } from '../links/haiku'
import { useSettings } from '../state/settings'
import type { DocTab } from '../state/workspace'
import { Checkbox, Hint, KindIcon } from './ui'
import './document-group.css'

const supported = (t: DocTab) => ['docx', 'pptx', 'xlsx'].includes(t.kind)
const fileName = (key: string) => key.split(/[\\/]/).pop() ?? key

/** The files the one in front updates with, under the title bar's button and dismissed like Share's panel. */
function GroupPanel({ tab, tabs, anchor, onClose }: { tab: DocTab; tabs: DocTab[]; anchor: RefObject<HTMLButtonElement | null>; onClose: () => void }) {
  const prefs = useDocumentGroups()
  const { reading, error } = useHaiku()
  const labs = useSettings(s => s.labs)
  const own = documentKey(tab)
  const group = groupOf(prefs, own)
  const keys = [...new Set([own, ...tabs.map(documentKey), ...(group ?? [])])]
  const members = keys.filter(k => k === own || sameScope(prefs, own, k))
  const without = tabs.filter(t => leftOut(t, labs)).map(documentKey)
  const panel = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0 })
  const close = useRef(onClose)
  close.current = onClose
  useLayoutEffect(() => {
    const place = () => {
      const rect = anchor.current?.getBoundingClientRect()
      const width = panel.current?.offsetWidth ?? 0
      if (rect) setPos({ x: Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8)), y: rect.bottom + 8 })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [anchor])
  useEffect(() => {
    panel.current?.focus({ preventScroll: true })
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || hasOpenModal()) return
      close.current()
      anchor.current?.focus({ preventScroll: true })
    }
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node
      if (!panel.current?.contains(target) && !anchor.current?.contains(target)) close.current()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [anchor])
  return createPortal(
    <div ref={panel} tabIndex={-1} className="menu group-panel" role="dialog" aria-labelledby="group-title"
      style={{ left: pos.x, top: pos.y, maxHeight: `calc(100vh - ${pos.y + 8}px)` }}>
      <h2 id="group-title">Files that update together</h2>
      {keys.map(key => {
        const file = tabs.find(t => documentKey(t) === key)
        const name = file && !file.path ? file.title : fileName(key)
        const out = without.includes(key)
        return <Checkbox key={key} checked={members.includes(key) && !out && (key === own || !without.includes(own))} disabled={key === own || out || without.includes(own)}
          onChange={on => setGroup(on ? [...members, key] : members.filter(k => k !== key))}
          label={<><KindIcon kind={file?.kind ?? kindFromPath(key) ?? ''} /><span title={file?.path ?? key}>{name}</span>
            {(out || !file) && <span className="faint">{out ? 'Has a password' : 'Closed'}</span>}</>} />
      })}
      {without.length > 0 && <Hint as="p" className="group-note">Files with a password are left out. You can change that in Settings › Labs.</Hint>}
      {(reading > 0 || error) && <Hint as="p" className="group-note">{reading > 0 ? 'Haiku is reading these files…' : error}</Hint>}
      {group && <>
        <div className="menu-sep" />
        <button type="button" className="menu-item" onClick={() => clearGroup(own)}><RotateCcw size={14} />Choose automatically</button>
      </>}
    </div>,
    document.body,
  )
}

export function DocumentGroup({ tabs, activeId }: { tabs: DocTab[]; activeId: string }) {
  const on = useSettings(s => s.labs.livingDocuments)
  const [open, setOpen] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  useEffect(() => reconcileGroups(tabs), [tabs])
  useEffect(() => setOpen(false), [activeId])
  const tab = tabs.find(t => t.id === activeId)
  if (!on || !tab || !supported(tab)) return null
  return <>
    <button ref={button} type="button" className="share-btn" title="Files that update together"
      aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen(!open)}>
      Group
    </button>
    {open && <GroupPanel tab={tab} tabs={tabs.filter(supported)} anchor={button} onClose={() => setOpen(false)} />}
  </>
}
