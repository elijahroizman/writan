// The list and its rows are the New File dialog's, so this loads their styles too.
import './new-file.css'
import './convert-dialog.css'
import { ArrowDown, ArrowUp } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import {
  bundleTabsToPdf,
  canExportMarkdown,
  canIncludeInPdfBundle,
  convertAndDeliver,
  copyTabAsMarkdown,
  targetsForKind,
  usesOcr,
} from '../lib/convert'
import type { ConvertFormat } from '../lib/convert'
import * as platform from '../lib/platform'
import { isKeptOut } from '../state/keptOut'
import { useConvertDialog } from '../state/modals'
import { getEditor, saveNear, useWorkspace } from '../state/workspace'
import { Dialog } from './Dialog'
import { Button, Checkbox, Hint, IconButton, Kbd, KindIcon, Segmented, TextField } from './ui'

export function ConvertModal() {
  const mode = useConvertDialog((s) => s.mode)
  return mode === 'bundle' ? <BundlePdfDialog /> : <ConvertFileDialog />
}

function ConvertFileDialog() {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const requestedId = useConvertDialog((s) => s.tabId)
  const close = useConvertDialog((s) => s.close)

  const tab = useMemo(() => tabs.find((t) => t.id === (requestedId ?? activeId)) ?? null, [tabs, requestedId, activeId])
  // A picture adds JPG, or PNG when it has see-through parts. Asked once, as the dialog opens.
  const [picture] = useState(() => (tab?.kind === 'image' ? (getEditor(tab.id)?.pictureTarget?.() ?? null) : null))
  const targets = useMemo(() => (tab ? targetsForKind(tab.kind, picture) : []), [tab, picture])

  const [index, setIndex] = useState(() => Math.max(0, targets.findIndex((t) => t.format === useConvertDialog.getState().format)))
  const [delivery, setDelivery] = useState<'open' | 'save'>('open')
  const [busy, setBusy] = useState<string | null>(null)
  const [ocrRunning, setOcrRunning] = useState(false)
  const [copied, setCopied] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const conversion = useRef<AbortController | null>(null)

  useEffect(() => {
    listRef.current?.focus()
    return () => conversion.current?.abort()
  }, [])

  const runConvert = async (format: ConvertFormat) => {
    if (!tab || busy || conversion.current) return
    const ocr = usesOcr(tab.kind, format)
    const job = new AbortController()
    conversion.current = job
    setError(null)
    setOcrRunning(ocr)
    setBusy(`Converting to ${format.toUpperCase()}…`)
    try {
      const ok = await convertAndDeliver(tab.id, format, delivery, { signal: job.signal, onProgress: setBusy, onOpened: close })
      if (ok) close()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      conversion.current = null
      setBusy(null)
      setOcrRunning(false)
    }
  }

  const dismiss = () => {
    if (ocrRunning) conversion.current?.abort()
    else close()
  }

  const runCopyMarkdown = async () => {
    if (!tab || busy) return
    setError(null)
    setBusy('Preparing Markdown…')
    try {
      await copyTabAsMarkdown(tab.id)
      setCopied(true)
      setTimeout(() => close(), 450)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(null)
    }
  }

  const onKeyRef = useRef<(e: KeyboardEvent) => void>(() => {})
  onKeyRef.current = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      dismiss()
    } else if (targets.length && e.key === 'ArrowDown') {
      setIndex((i) => (i + 1) % targets.length)
    } else if (targets.length && e.key === 'ArrowUp') {
      setIndex((i) => (i - 1 + targets.length) % targets.length)
    } else if (targets.length && e.key === 'Enter' && !busy) {
      if (e.target instanceof HTMLButtonElement && !e.target.closest('.new-file-list')) return
      void runConvert((targets[index] ?? targets[0]).format)
    } else if (!e.metaKey && !e.ctrlKey && !e.altKey && !busy) {
      const at = Number(e.key)
      if (at >= 1 && at <= Math.min(9, targets.length)) {
        void runConvert(targets[at - 1].format)
      } else {
        return
      }
    } else {
      return
    }
    e.preventDefault()
    e.stopPropagation()
  }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => onKeyRef.current(e)
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  if (!tab) return null
  const target = targets[index] ?? targets[0]

  return (
    <Dialog
      title={`Convert “${tab.title}”`}
      className="convert-dialog"
      escape={false}
      ready={!!target && !busy}
      error={error}
      save="Convert"
      onSave={() => void runConvert(target.format)}
      onClose={dismiss}
      more={
        canExportMarkdown(tab.kind) && (
          <Button disabled={!!busy} onClick={() => void runCopyMarkdown()}>
            {copied ? 'Copied' : 'Copy as Markdown'}
          </Button>
        )
      }
    >
      {targets.length === 0 ? (
        <Hint>Writan can’t convert this kind of file.</Hint>
      ) : (
        <>
          <div className="new-file-list" role="listbox" aria-label="Format" tabIndex={-1} ref={listRef} aria-activedescendant={target && `convert-${target.format}`}>
            {targets.map((t, i) => (
              <button
                key={t.format}
                id={`convert-${t.format}`}
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={t === target}
                disabled={!!busy}
                title={t.hint}
                className={`new-file-item ${t === target ? 'on' : ''}`}
                onClick={() => setIndex(i)}
                onDoubleClick={() => void runConvert(t.format)}
              >
                <span className="new-file-icon">
                  <KindIcon kind={t.format === 'jpg' || t.format === 'png' ? 'image' : t.format} size={15} />
                </span>
                <span className="new-file-name">{t.label}</span>
                <span className="new-file-ext">.{t.format}</span>
                {i < 9 && <Kbd keys={String(i + 1)} />}
              </button>
            ))}
          </div>
          <Segmented
            value={delivery}
            disabled={!!busy}
            options={[
              { value: 'open', label: 'Open in a tab' },
              { value: 'save', label: 'Save as a file' },
            ]}
            onChange={setDelivery}
          />
        </>
      )}
      {busy && (
        <Hint>
          <span role="status">{busy}</span>
        </Hint>
      )}
    </Dialog>
  )
}

function BundlePdfDialog() {
  const tabs = useWorkspace((s) => s.tabs)
  const close = useConvertDialog((s) => s.close)

  const eligible = useMemo(() => tabs.filter((t) => canIncludeInPdfBundle(t.kind)), [tabs])
  const [order, setOrder] = useState<string[]>(() => eligible.map((t) => t.id))
  const [selected, setSelected] = useState<Set<string>>(() => new Set(eligible.map((t) => t.id)))
  const [name, setName] = useState(() => (eligible.length > 0 ? `${eligible[0].title} bundle` : 'Bundle'))
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const orderedTabs = useMemo(() => {
    const byId = new Map(eligible.map((t) => [t.id, t]))
    const list = order.map((id) => byId.get(id)).filter((t): t is (typeof eligible)[number] => !!t)
    for (const t of eligible) {
      if (!order.includes(t.id)) list.push(t)
    }
    return list
  }, [eligible, order])

  const chosenTabs = orderedTabs.filter((t) => selected.has(t.id))

  const toggle = (id: string) => {
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  const move = (idx: number, delta: -1 | 1) => {
    const nextIdx = idx + delta
    if (nextIdx < 0 || nextIdx >= orderedTabs.length) return
    const ids = orderedTabs.map((t) => t.id)
    const [moved] = ids.splice(idx, 1)
    ids.splice(nextIdx, 0, moved)
    setOrder(ids)
  }

  const runBundle = async (delivery: 'open' | 'save') => {
    if (!chosenTabs.length || busy) return
    setError(null)
    setBusy(`Preparing ${chosenTabs.length} file${chosenTabs.length === 1 ? '' : 's'}…`)
    try {
      const pdfBytes = await bundleTabsToPdf(chosenTabs, (done, total, current) => {
        setBusy(done < total ? `Rendering “${current}” (${done + 1}/${total})…` : current)
      })
      const cleanName = (name.trim() || 'Bundle').replace(/\.pdf$/i, '') + '.pdf'
      const near = saveNear(chosenTabs[0])
      const from = (chosenTabs.find(isKeptOut) ?? chosenTabs[0]).id
      if (delivery === 'save') {
        const saved = await platform.saveBytesAs(cleanName, pdfBytes, near, undefined, from)
        if (saved) close()
      } else {
        close()
        useWorkspace.getState().openUnsaved(pdfBytes, cleanName, { near, from })
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(null)
    }
  }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        close()
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [close])

  const count = chosenTabs.length
  return (
    <Dialog
      title="Bundle open files into one PDF"
      className="convert-dialog bundle-dialog"
      size="medium"
      escape={false}
      ready={count > 0 && !busy}
      error={error}
      save={count > 1 ? `Merge ${count} files` : 'Make PDF'}
      onSave={() => void runBundle('open')}
      onClose={close}
      more={
        orderedTabs.length > 0 && (
          <Button disabled={!count || !!busy} onClick={() => void runBundle('save')}>
            Save PDF…
          </Button>
        )
      }
    >
      {orderedTabs.length === 0 ? (
        <Hint>Open the documents, pictures or PDFs to put in it first.</Hint>
      ) : (
        <>
          <div className="bundle-list">
            {orderedTabs.map((t, i) => (
              <div key={t.id} className="bundle-row">
                <Checkbox
                  className="bundle-check"
                  checked={selected.has(t.id)}
                  disabled={!!busy}
                  onChange={() => toggle(t.id)}
                  label={
                    <>
                      <KindIcon kind={t.kind} size={15} />
                      <span className="bundle-title">{t.title}</span>
                    </>
                  }
                />
                <IconButton size="sm" label={`Move ${t.title} up`} disabled={i === 0 || !!busy} onClick={() => move(i, -1)}>
                  <ArrowUp size={13} />
                </IconButton>
                <IconButton size="sm" label={`Move ${t.title} down`} disabled={i === orderedTabs.length - 1 || !!busy} onClick={() => move(i, 1)}>
                  <ArrowDown size={13} />
                </IconButton>
              </div>
            ))}
          </div>
          <TextField label="Name" suffix=".pdf" value={name} placeholder="Bundle" disabled={!!busy} onChange={(e) => setName(e.target.value)} />
        </>
      )}
      {busy && (
        <Hint>
          <span role="status">{busy}</span>
        </Hint>
      )}
    </Dialog>
  )
}
