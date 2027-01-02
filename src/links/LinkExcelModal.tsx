import './link-excel.css'
import { useMemo, useState } from 'react'
import { createPortal } from 'react-dom'
import { Dialog } from '../components/Dialog'
import { Checkbox, Hint, Segmented, SelectField, TextField } from '../components/ui'
import { ChartSvg } from '../engine/sheets/Chart'
import type { ExcelLinksController, OpenWorkbook } from './excelLinks'
import { cutNote, selectionToA1 } from './excelLinks'
import { useWorkspace } from '../state/workspace'

interface LinkExcelModalProps {
  open: boolean
  onClose: () => void
  controller: ExcelLinksController
}

export function LinkExcelModal({ open, onClose, controller }: LinkExcelModalProps) {
  const workbooks = controller.openWorkbooks
  const [tabId, setTabId] = useState<string>('')
  const [kind, setKind] = useState<'range' | 'chart'>('range')
  const [sheet, setSheet] = useState<string>('')
  const [range, setRange] = useState<string>('A1:C5')
  const [chartIndex, setChartIndex] = useState<number>(0)
  const [autoUpdate, setAutoUpdate] = useState<boolean>(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const selectedWb: OpenWorkbook | null = useMemo(
    () => workbooks.find((w) => w.tabId === tabId) ?? workbooks[0] ?? null,
    [workbooks, tabId],
  )

  // Start from the workbook's own sheet and selection each time the dialog opens or its workbook
  // changes. This runs during render, not in an effect, so the dialog's first frame already shows
  // them: an effect runs after the dialog is on screen and would replace a range typed or pasted
  // into the field before then.
  const startKey = open && selectedWb ? selectedWb.tabId : null
  const [startedFor, setStartedFor] = useState<string | null>(null)
  if (startKey !== startedFor) {
    setStartedFor(startKey)
    if (startKey && selectedWb) {
      setTabId(selectedWb.tabId)
      const activeIdx = selectedWb.engine.state.sheet
      setSheet(selectedWb.engine.sheets[activeIdx]?.name ?? selectedWb.engine.sheets[0]?.name ?? '')
      setRange(selectionToA1(selectedWb.engine.state.anchor, selectedWb.engine.state.focus))
      setChartIndex(0)
      setError(null)
    }
  }

  const sheetIdx = useMemo(() => {
    if (!selectedWb) return 0
    const idx = selectedWb.engine.sheets.findIndex((s) => s.name === sheet)
    return idx >= 0 ? idx : 0
  }, [selectedWb, sheet])

  const chartsOnSheet = useMemo(() => {
    if (!open || !selectedWb) return []
    return selectedWb.engine.chartsOf(sheetIdx)
  }, [open, selectedWb, sheetIdx])

  const rangePreview = useMemo(() => {
    if (!open || !selectedWb || kind !== 'range' || !range.trim()) return null
    return selectedWb.engine.rangeSnapshot(sheetIdx, range.trim())
  }, [open, selectedWb, kind, sheetIdx, range])

  if (!open) return null

  const handleInsert = async () => {
    if (!selectedWb) return
    setBusy(true)
    setError(null)
    try {
      if (kind === 'range') {
        const res = await controller.insertRange({
          workbook: selectedWb,
          sheet: selectedWb.engine.sheets[sheetIdx]?.name ?? sheet,
          range: range.trim() || 'A1',
          autoUpdate,
        })
        if (!res) {
          setError('Could not read that range. Use A1 notation like A1:C5.')
          return
        }
      } else {
        const res = await controller.insertChart({
          workbook: selectedWb,
          sheet: selectedWb.engine.sheets[sheetIdx]?.name ?? sheet,
          chartIndex,
          autoUpdate,
        })
        if (!res) {
          setError('Select a chart from the sheet first.')
          return
        }
      }
      onClose()
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const canInsert = !busy && !!selectedWb && (kind === 'range' ? !!rangePreview : chartsOnSheet.length > 0)
  const sheets = selectedWb?.engine.sheets ?? []

  return createPortal(
    <Dialog
      title="Link from Excel"
      hint={workbooks.length ? undefined : 'Open the workbook in Writan first. Then pick cells or a chart from it here.'}
      size="wide"
      ownKeys
      ready={workbooks.length ? canInsert : !busy}
      error={error}
      save={workbooks.length ? (busy ? 'Inserting…' : 'Insert') : 'Open a workbook…'}
      onSave={() => void (workbooks.length ? handleInsert() : useWorkspace.getState().openDialog())}
      onClose={onClose}
    >
      {workbooks.length > 0 && (
        <>
          <div className="grid-2">
            <SelectField testId="excel-link-workbook" label="Workbook" value={selectedWb?.tabId ?? ''} options={workbooks.map((w) => ({ value: w.tabId, label: w.name }))} onChange={setTabId} />
            <SelectField
              testId="excel-link-sheet"
              label="Sheet"
              value={sheets[sheetIdx]?.name ?? ''}
              options={sheets.map((s) => ({ value: s.name, label: s.name }))}
              onChange={(name) => {
                setSheet(name)
                setChartIndex(0)
              }}
            />
          </div>
          <Segmented
            value={kind}
            options={[
              { value: 'range', label: 'Cells' },
              { value: 'chart', label: `Chart (${chartsOnSheet.length})` },
            ]}
            onChange={setKind}
          />
          {kind === 'range' ? (
            <>
              <TextField data-testid="excel-link-range" label="Range" value={range} placeholder="A1:C5" onChange={(e) => setRange(e.target.value)} />
              {rangePreview ? (
                <div className="link-preview cells">
                  {rangePreview.cut && <p role="status">This range is too big for a link. {cutNote(rangePreview.cut)}</p>}
                  <table>
                    <tbody>
                      {rangePreview.rows.slice(0, 6).map((row, ri) => (
                        <tr key={ri}>
                          {row.slice(0, 6).map((cell, ci) => (
                            <td key={ci} style={{ fontWeight: cell.bold ? 600 : undefined, fontStyle: cell.italic ? 'italic' : undefined }}>
                              {cell.text || '\u00a0'}
                            </td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : (
                <Hint>Type a range, such as A1:C4.</Hint>
              )}
            </>
          ) : chartsOnSheet.length === 0 ? (
            <Hint>“{sheets[sheetIdx]?.name}” has no charts.</Hint>
          ) : (
            <>
              <SelectField testId="excel-link-chart-select" label="Chart" value={String(chartIndex)} options={chartsOnSheet.map((c, i) => ({ value: String(i), label: c.title || `Chart ${i + 1}` }))} onChange={(v) => setChartIndex(Number(v))} />
              {chartsOnSheet[chartIndex] && (
                <div className="link-preview">
                  <ChartSvg chart={chartsOnSheet[chartIndex]} width={420} height={210} />
                </div>
              )}
            </>
          )}
          <Checkbox checked={autoUpdate} onChange={setAutoUpdate} label="Update when the workbook changes" />
        </>
      )}
    </Dialog>,
    document.body,
  )
}
