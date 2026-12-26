// One tab's editor, loaded the first time it's needed. The app's shell (App.tsx) and the web
// shell for guests of a shared document (web/WebApp.tsx) both show documents through it.

import { Component, lazy, memo, Suspense, useEffect, useMemo, useState } from 'react'
import type { ComponentType, ErrorInfo, ReactNode } from 'react'
import { CenterState } from './ui'
import { engineKindOf } from '../engine/kind'
import type { DocKind } from '../lib/kinds'
import { isProtected } from '../lib/officeTypes'
import { documentFailed, editorShown } from '../lib/analytics/documents'
import { kindOf } from '../lib/analytics/events'
import { trackError } from '../lib/analytics/usage'
import { ensureTabLoaded, useWoken, useWorkspace } from '../state/workspace'
import { cachedEditor, loadEditor, type EditorProps } from './editorLoader'
import { warmMarkdownWorker } from '../editors/markdown/startWorker'

const LockedTab = lazy(() => import('./LockedTab').then((m) => ({ default: m.LockedTab })))
const WaitingTab = lazy(() => import('./WaitingTab').then((m) => ({ default: m.WaitingTab })))

export { loadEditor, OFFICE_KINDS, type EditorProps } from './editorLoader'

function Throw({ error }: { error: Error }): never {
  throw error
}

class EditorBoundary extends Component<{ name: string; tabId: string; kind: DocKind; children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null }
  static getDerivedStateFromError(error: Error) {
    return { error }
  }
  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(error, info.componentStack)
    documentFailed(this.props.tabId, 'render')
    trackError(error, 'render', kindOf(this.props.kind))
  }
  render() {
    if (!this.state.error) return this.props.children
    return (
      <CenterState title={`Couldn’t open “${this.props.name}”`}>
        <p className="muted">The file may be damaged or use features Writan can’t read yet.</p>
        <code className="faint mono" style={{ fontSize: 12, userSelect: 'text' }}>
          {this.state.error.message}
        </code>
      </CenterState>
    )
  }
}

/**
 * One tab's editor. Memoized so switching tabs only re-renders the two tabs involved.
 * A tab's editor loads the first time the tab is shown: tabs restored from the last session or
 * opened in the background cost nothing (a large document can take hundreds of MB in WebKit)
 * until you look at them. After that it stays loaded, so switching back is instant.
 *
 * Loads editor modules directly instead of through React.lazy + Suspense: React holds a
 * suspended fallback on screen for ~300 ms even when the local chunk resolves in a few
 * milliseconds, adding noticeable lag to every first document open or creation.
 */
export const EditorSlot = memo(function EditorSlot({ tab, active, pane }: EditorProps & { pane?: 'left' | 'right' }) {
  const visible = !!pane && !active
  // An agent can wake a tab nobody has looked at yet, to work in it.
  const woken = useWoken((s) => !!s[tab.id])
  const [shown, setShown] = useState(active || visible || woken)
  if ((active || visible || woken) && !shown) setShown(true)

  const [loaded, setLoaded] = useState<{ kind: string; Editor: ComponentType<EditorProps> } | null>(() => {
    const Editor = cachedEditor(tab.kind)
    return Editor ? { kind: tab.kind, Editor } : null
  })
  const [loadError, setLoadError] = useState<{ kind: string; loadId: number; error: Error } | null>(null)

  const Editor = loaded?.kind === tab.kind ? loaded.Editor : cachedEditor(tab.kind)
  const error = loadError && loadError.kind === tab.kind && loadError.loadId === tab.loadId ? loadError.error : null

  const locked = useMemo(() => !!engineKindOf(tab.kind) && !!tab.bytes && isProtected(tab.bytes), [tab.kind, tab.bytes])

  useEffect(() => {
    if (shown && tab.deferred) void ensureTabLoaded(tab.id)
    if (shown && !tab.deferred) editorShown(tab.id)
  }, [shown, tab.deferred, tab.id])

  useEffect(() => {
    if (shown && tab.kind === 'md' && tab.bytes && !error && !cachedEditor('md')) {
      return warmMarkdownWorker(tab.bytes.byteLength)
    }
  }, [shown, tab.kind, tab.bytes, error])

  useEffect(() => {
    if (!shown || tab.deferred || Editor) return
    let live = true
    loadEditor(tab.kind).then(
      (m) => {
        if (live) setLoaded({ kind: tab.kind, Editor: m.default })
      },
      (err) => {
        if (live) setLoadError({ kind: tab.kind, loadId: tab.loadId, error: err instanceof Error ? err : new Error(String(err)) })
      },
    )
    return () => {
      live = false
    }
  }, [shown, tab.deferred, tab.kind, tab.loadId, Editor])

  return (
    <div
      className="view"
      data-active={active || visible}
      data-pane={pane}
      data-focused={pane ? active : undefined}
      data-report-tab={tab.id}
      inert={!active && !visible}
      // In split view, using the other pane moves the focus (and the commands) to it.
      onPointerDownCapture={visible ? () => useWorkspace.getState().activate(tab.id) : undefined}
      onFocusCapture={visible ? () => useWorkspace.getState().activate(tab.id) : undefined}
    >
      {shown &&
        (tab.waiting ? (
          <Suspense fallback={<CenterState spinner />}>
            <WaitingTab tab={tab} />
          </Suspense>
        ) : tab.deferred ? (
          <CenterState spinner />
        ) : (
          <EditorBoundary key={tab.loadId} name={tab.title} tabId={tab.id} kind={tab.kind}>
            {error ? (
              <Throw error={error} />
            ) : locked ? (
              <Suspense fallback={<CenterState spinner />}>
                <LockedTab tab={tab} active={active} />
              </Suspense>
            ) : Editor ? (
              <Editor key={tab.loadId} tab={tab} active={active} visible={visible} />
            ) : (
              <CenterState spinner />
            )}
          </EditorBoundary>
        ))}
    </div>
  )
})
