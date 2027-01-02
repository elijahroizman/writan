import './render-report.css'
import { useEffect, useState } from 'react'
import { prepareRenderReport, renderReportZip, REPORT_RETENTION_DAYS, sendRenderReport, type PreparedRenderReport } from '../lib/renderReport'
import { useRenderReport } from '../state/renderReport'
import { formatVersionSize } from '../state/modals'
import { Dialog } from './Dialog'
import { TextArea } from './ui'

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

  const sent = phase.name === 'sent'
  const sending = phase.name === 'sending'

  return (
    <Dialog
      title={sent ? 'Report sent' : 'This document looks wrong'}
      hint={sent || ready ? undefined : phase.name === 'preparing' ? 'Preparing a preview…' : undefined}
      className="render-report-dialog"
      size={sent ? '' : 'large'}
      escape={!sending}
      enter={false}
      ready={phase.name !== 'preparing' && !sending}
      cancel={!sent && !sending}
      error={phase.name === 'error' ? phase.message : null}
      save={sent ? 'Done' : sending ? 'Sending…' : phase.name === 'error' ? 'Try again' : 'Send report'}
      onSave={() => {
        if (sent) close()
        else if (report) void send(report)
        else setAttempt((count) => count + 1)
      }}
      onClose={dismiss}
    >
      {ready && report && (
        <>
          <div className="render-report-preview" tabIndex={0}>
            <img src={report.screenshotDataUrl} alt={`Screenshot preview of ${report.fileName}`} />
          </div>
          <div className="render-report-facts">
            <h3>Exactly what will be sent</h3>
            <ul>
              <li>
                {report.fileName} ({formatVersionSize(report.bytes.length)}){report.unprotected && ', without its password'}
              </li>
              <li>This screenshot of it</li>
              <li>Writan’s version, the file’s type and size, and your system and its language</li>
              <li>What you write below</li>
            </ul>
            <p>It goes privately to Writan’s developer and is deleted after {REPORT_RETENTION_DAYS} days.</p>
          </div>
          <TextArea className="render-report-note" aria-label="What looks wrong?" placeholder="What looks wrong? For example, the table columns overlap on page 2." value={note} maxLength={1000} rows={3} disabled={sending} onChange={(event) => setNote(event.target.value)} />
        </>
      )}
      {sent && (
        <p className="render-report-sent" role="status">
          Thank you. It went privately to Writan’s developer, and is deleted after {REPORT_RETENTION_DAYS} days.
        </p>
      )}
    </Dialog>
  )
}
