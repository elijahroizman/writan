import './render-report.css'
import { FileWarning, Send } from 'lucide-react'
import { useEffect, useState } from 'react'
import { prepareRenderReport, renderReportZip, REPORT_RETENTION_DAYS, sendRenderReport, type PreparedRenderReport } from '../lib/renderReport'
import { useRenderReport } from '../state/renderReport'
import { formatVersionSize } from '../state/modals'
import { Button, Modal } from './ui'

type Phase =
  | { name: 'preparing' }
  | { name: 'ready'; report: PreparedRenderReport }
  | { name: 'sending'; report: PreparedRenderReport }
  | { name: 'sent' }
  | { name: 'error'; message: string; report?: PreparedRenderReport }

/** The consent dialog for a rendering report: a local preview first, upload only after Send. */
export function RenderReportDialog() {
  const tabId = useRenderReport((s) => s.tabId)
  const close = useRenderReport((s) => s.close)
  const [phase, setPhase] = useState<Phase>({ name: 'preparing' })
  const [note, setNote] = useState('')
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!tabId) return
    let alive = true
    setPhase({ name: 'preparing' })
    setNote('')
    prepareRenderReport(tabId)
      .then((report) => alive && setPhase({ name: 'ready', report }))
      .catch((err) => alive && setPhase({ name: 'error', message: err instanceof Error ? err.message : String(err) }))
    return () => {
      alive = false
    }
  }, [tabId, attempt])

  if (!tabId) return null

  const dismiss = () => {
    if (phase.name !== 'sending') close()
  }

  const send = async (report: PreparedRenderReport) => {
    setPhase({ name: 'sending', report })
    try {
      const zip = await renderReportZip(report, note.trim())
      await sendRenderReport(zip)
      setPhase({ name: 'sent' })
    } catch (err) {
      setPhase({ name: 'error', report, message: err instanceof Error ? err.message : String(err) })
    }
  }

  const ready = phase.name === 'ready' || phase.name === 'sending' || (phase.name === 'error' && !!phase.report)
  const report = 'report' in phase ? phase.report : undefined

  return (
    <Modal placement="center" dim="light" layer="dialog" onClose={dismiss}>
      <div className="render-report-dialog" role="dialog" aria-modal="true" aria-labelledby="render-report-title">
        <div className="render-report-head">
          <FileWarning size={20} />
          <div>
            <h2 id="render-report-title">This document looks wrong</h2>
            <p className="muted">Send Writan’s developer a copy so the rendering bug can be reproduced.</p>
          </div>
        </div>

        {phase.name === 'preparing' && <p className="render-report-status muted">Preparing a local preview…</p>}
        {phase.name === 'error' && !phase.report && <p className="render-report-error" role="alert">{phase.message}</p>}

        {ready && report && (
          <>
            <div className="render-report-preview" tabIndex={0}>
              <img src={report.screenshotDataUrl} alt={`Screenshot preview of ${report.fileName}`} />
            </div>
            <div className="render-report-facts">
              <h3>Exactly what will be sent</h3>
              <ul>
                <li>
                  The document file <strong>{report.fileName}</strong> ({formatVersionSize(report.bytes.length)}){report.unprotected && ', without its password'}
                </li>
                <li>
                  This screenshot of the document view ({report.screenshotWidth} × {report.screenshotHeight})
                </li>
                <li>Writan’s version, document type, file size, system type and language</li>
                <li>Your note below</li>
              </ul>
              <p>
                The report goes privately to Writan’s developer and isn’t published. The document and screenshot are deleted after {REPORT_RETENTION_DAYS} days. No folder path or collaborator name is included. This is separate from anonymous usage data, which never includes documents, and nothing has been sent yet.
              </p>
            </div>
            <label className="render-report-note-label">
              What looks wrong? (optional)
              <textarea
                className="render-report-note"
                value={note}
                maxLength={1000}
                rows={3}
                placeholder="Example: the table columns overlap on page 2"
                disabled={phase.name === 'sending'}
                onChange={(event) => setNote(event.target.value)}
              />
            </label>
          </>
        )}

        {phase.name === 'sent' && (
          <div className="render-report-sent" role="status">
            <h3>Report sent</h3>
            <p>Thank you. It went privately to Writan’s developer, and the document and screenshot are deleted after {REPORT_RETENTION_DAYS} days.</p>
          </div>
        )}
        {phase.name === 'error' && phase.report && <p className="render-report-error" role="alert">{phase.message}</p>}
        {phase.name === 'sending' && <p className="render-report-status muted" role="status">Sending report…</p>}

        <div className="render-report-actions">
          {phase.name === 'sent' ? (
            <Button variant="primary" onClick={close}>Done</Button>
          ) : (
            <>
              <Button onClick={dismiss} disabled={phase.name === 'sending'}>Cancel</Button>
              <Button
                variant="primary"
                disabled={phase.name !== 'ready' && phase.name !== 'error'}
                onClick={() => {
                  if (report) void send(report)
                  else setAttempt((count) => count + 1)
                }}
              >
                <Send size={14} />
                {phase.name === 'error' ? 'Try again' : 'Send report'}
              </Button>
            </>
          )}
        </div>
      </div>
    </Modal>
  )
}
