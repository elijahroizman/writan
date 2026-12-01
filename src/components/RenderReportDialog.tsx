import { FileWarning, Send } from 'lucide-react'
import { useEffect, useState } from 'react'
import { prepareRenderReport, renderReportZip, sendRenderReport, type PreparedRenderReport } from '../lib/renderReport'
import { useRenderReport } from '../state/renderReport'
import { formatVersionSize } from '../state/modals'
import { Button, Modal } from './ui'

type Phase =
  | { name: 'preparing' }
  | { name: 'ready'; report: PreparedRenderReport }
  | { name: 'sending'; report: PreparedRenderReport }
  | { name: 'sent'; id?: string }
  | { name: 'error'; message: string; report?: PreparedRenderReport }

/** The consent dialog for a rendering report: a local preview first, upload only after Send. */
export function RenderReportDialog() {
  const tabId = useRenderReport((s) => s.tabId)
  const close = useRenderReport((s) => s.close)
  const [phase, setPhase] = useState<Phase>({ name: 'preparing' })

  useEffect(() => {
    if (!tabId) return
    let alive = true
    setPhase({ name: 'preparing' })
    prepareRenderReport(tabId)
      .then((report) => alive && setPhase({ name: 'ready', report }))
      .catch((err) => alive && setPhase({ name: 'error', message: err instanceof Error ? err.message : String(err) }))
    return () => {
      alive = false
    }
  }, [tabId])

  if (!tabId) return null

  const dismiss = () => {
    if (phase.name !== 'sending') close()
  }

  const send = async (report: PreparedRenderReport) => {
    setPhase({ name: 'sending', report })
    try {
      const zip = await renderReportZip(report)
      const result = await sendRenderReport(zip)
      setPhase({ name: 'sent', id: result.id })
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
            <div className="render-report-preview">
              <img src={report.screenshotDataUrl} alt={`Screenshot preview of ${report.fileName}`} />
            </div>
            <div className="render-report-facts">
              <h3>Exactly what will be sent</h3>
              <ul>
                <li>
                  The document file <strong>{report.fileName}</strong> ({formatVersionSize(report.bytes.length)})
                </li>
                <li>
                  This screenshot of the document view ({report.screenshotWidth} × {report.screenshotHeight})
                </li>
                <li>Writan’s version, document type, file size, system type and language</li>
              </ul>
              <p>
                No folder path or collaborator name is included. This is separate from anonymous usage data, which never includes documents, and nothing has been sent yet.
              </p>
            </div>
          </>
        )}

        {phase.name === 'sent' && (
          <div className="render-report-sent" role="status">
            <h3>Report sent</h3>
            <p>Thank you — the document and screenshot were sent for debugging.{phase.id ? ` Report ${phase.id}.` : ''}</p>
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
                onClick={() => report && void send(report)}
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
