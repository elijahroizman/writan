import './latex-math.css'
import { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Dialog } from '../components/Dialog'
import { Button, ColorField, NumberField, Segmented, TextArea } from '../components/ui'
import type { LatexMathSpec } from './latexTag'
import { normalizeHexColor } from './latexTag'
import { LATEX_SNIPPETS, latexToOmml, renderLatexToSvg } from './latexMath'
import { loadMath, mathModule } from './mathEngine'

function isLightColor(hex: string): boolean {
  const clean = hex.replace(/^#/, '')
  if (clean.length !== 6) return false
  const r = parseInt(clean.slice(0, 2), 16)
  const g = parseInt(clean.slice(2, 4), 16)
  const b = parseInt(clean.slice(4, 6), 16)
  return (0.299 * r + 0.587 * g + 0.114 * b) / 255 > 0.72
}

export interface LatexMathModalProps {
  open: boolean
  mode: 'insert' | 'edit'
  targetLabel: 'Word' | 'Slides'
  initialSpec: LatexMathSpec
  onClose: () => void
  onCommit: (result: { spec: LatexMathSpec; omml: string; linear: string; fingerprint: string; width: number; height: number }) => void
}

export function LatexMathModal({ open, mode, targetLabel, initialSpec, onClose, onCommit }: LatexMathModalProps) {
  const [latex, setLatex] = useState(initialSpec.latex)
  const [display, setDisplay] = useState(initialSpec.display)
  const [fontSizePt, setFontSizePt] = useState(initialSpec.fontSizePt)
  const [color, setColor] = useState(normalizeHexColor(initialSpec.color))
  const [busy, setBusy] = useState(false)
  const [submitError, setSubmitError] = useState<string | null>(null)
  // The math module draws the preview; it loads the first time the editor opens.
  const [mathReady, setMathReady] = useState(() => mathModule() !== null)
  const inputRef = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    if (!open || mathReady) return
    let alive = true
    loadMath().then(
      () => alive && setMathReady(true),
      (err: unknown) => alive && setSubmitError(err instanceof Error ? err.message : String(err)),
    )
    return () => {
      alive = false
    }
  }, [open, mathReady])

  useEffect(() => {
    if (!open) return
    setLatex(initialSpec.latex)
    setDisplay(initialSpec.display)
    setFontSizePt(initialSpec.fontSizePt)
    setColor(normalizeHexColor(initialSpec.color))
    setBusy(false)
    setSubmitError(null)
    requestAnimationFrame(() => {
      const el = inputRef.current
      if (!el) return
      el.focus()
      el.setSelectionRange(el.value.length, el.value.length)
    })
  }, [open, initialSpec])

  const spec: LatexMathSpec = useMemo(
    () => ({
      latex,
      display,
      fontSizePt: Math.max(6, Math.min(144, Number.isFinite(fontSizePt) ? fontSizePt : 12)),
      color: normalizeHexColor(color),
    }),
    [latex, display, fontSizePt, color],
  )

  const preview = useMemo(() => {
    if (!open) return null
    if (!spec.latex.trim()) return { svg: '', width: 0, height: 0 }
    if (!mathReady) return null
    return renderLatexToSvg(spec)
  }, [open, spec, mathReady])

  if (!open) return null

  const canSubmit = !busy && !!spec.latex.trim() && !!preview?.svg && !preview.error

  const insertSnippet = (snippet: string) => {
    const el = inputRef.current
    if (!el) {
      setLatex((prev) => prev + snippet)
      return
    }
    const start = el.selectionStart ?? latex.length
    const end = el.selectionEnd ?? latex.length
    const next = latex.slice(0, start) + snippet + latex.slice(end)
    setLatex(next)
    requestAnimationFrame(() => {
      el.focus()
      const pos = start + snippet.length
      el.setSelectionRange(pos, pos)
    })
  }

  const handleSubmit = () => {
    if (!canSubmit || !preview) return
    setBusy(true)
    setSubmitError(null)
    try {
      const target = targetLabel === 'Word' ? 'word' : 'slides'
      const { omml, linear, fingerprint } = latexToOmml(spec, target)
      onCommit({ spec, omml, linear, fingerprint, width: preview.width, height: preview.height })
      onClose()
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  return createPortal(
    <Dialog
      title={mode === 'edit' ? 'Edit equation' : 'Equation'}
      size="wide"
      ownKeys
      ready={canSubmit}
      error={submitError}
      save={busy ? 'Rendering…' : mode === 'edit' ? 'Save' : 'Insert'}
      onSave={handleSubmit}
      onClose={onClose}
    >
      <TextArea
        id="writan-latex-input"
        ref={inputRef}
        className="latex-input"
        aria-label="LaTeX"
        value={latex}
        placeholder="\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}"
        spellCheck={false}
        onChange={(e) => setLatex(e.target.value)}
        onKeyDown={(e) => {
          if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
            e.preventDefault()
            handleSubmit()
          }
        }}
      />
      <div className="latex-snippets">
        {LATEX_SNIPPETS.map((s) => (
          <Button key={s.label} title={s.title} onMouseDown={(e) => e.preventDefault()} onClick={() => insertSnippet(s.insert)}>
            {s.label}
          </Button>
        ))}
      </div>
      <div className="grid-2">
        <Segmented
          value={display ? 'display' : 'inline'}
          options={[
            { value: 'inline', label: 'In the text' },
            { value: 'display', label: 'On its own line' },
          ]}
          onChange={(v) => setDisplay(v === 'display')}
        />
        <NumberField label="Size" suffix="pt" min={6} max={144} value={fontSizePt} onCommit={setFontSizePt} />
      </div>
      <ColorField label="Color" value={spec.color} onChange={(hex) => setColor(`#${hex}`)} />
      <div data-testid="latex-math-preview" className={`latex-preview ${isLightColor(spec.color) ? 'dark' : ''}`}>
        {!spec.latex.trim() ? 'The equation shows here' : preview?.error ? <span className="error">{preview.error}</span> : preview?.svg ? <div dangerouslySetInnerHTML={{ __html: preview.svg }} /> : null}
      </div>
    </Dialog>,
    document.body,
  )
}
