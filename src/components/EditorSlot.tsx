// One tab's editor, loaded the first time it's needed. The app's shell (App.tsx) and the web
// shell for guests of a shared document (web/WebApp.tsx) both show documents through it.

import { Component, lazy, memo, Suspense, useEffect, useMemo, useState } from 'react'
import type { ComponentType, ErrorInfo, ReactNode } from 'react'
import { CenterState } from './ui'
import type { DocKind } from '../lib/kinds'
import { engineKindOf } from '../engine/kind'
import { documentFailed, editorShown } from '../lib/analytics/documents'
import { kindOf } from '../lib/analytics/events'
import { trackError } from '../lib/analytics/usage'
import type { DocTab } from '../state/workspace'
import { ensureTabLoaded, useWoken, useWorkspace } from '../state/workspace'

export interface EditorProps {
  tab: DocTab
  active: boolean
  /** On screen in split view's other pane: not focused, but not to be put to sleep either. */
  visible?: boolean
}

// Each editor loads only when a tab of that type opens, which keeps launch fast. Word,
// PowerPoint, PDF, Markdown and text live here. Images is built in too, but its viewer is the
// plugin bundle at /plugins/images/, so that kind falls through to PluginEditor, as optional
// plugins do (see plugins/api.ts).
//
// The office editors (Word, PowerPoint, Excel) also load while the app sits idle after launch,
// with the document engine and its fonts, so the first document opens without waiting for them.
// An editor that has loaded renders directly rather than through Suspense: React holds back a
// suspended view for up to 300 ms after showing its fallback, which would be most of the time
// it takes to open a document.
type EditorModule = { default: ComponentType<EditorProps> }
const EDITOR_LOADERS: Record<string, () => Promise<EditorModule>> = {
  md: () => import('../editors/markdown/MarkdownEditor'),
  txt: () => import('../editors/text/TextEditor'),
  pdf: () => import('../editors/pdf/PdfEditor'),
  docx: () => import('../editors/docx/DocxEditor'),
  pptx: () => import('../editors/pptx/PptxEditor'),
  xlsx: () => import('../editors/xlsx/SheetEditor'),
  csv: () => import('../editors/xlsx/SheetEditor'),
}
export const loadedEditors: Record<string, ComponentType<EditorProps>> = {}
export const OFFICE_KINDS: ReadonlySet<string> = new Set(['docx', 'pptx', 'xlsx', 'csv'])
export const loadEditor = (kind: string, { warmEngine = true }: { warmEngine?: boolean } = {}) => {
  // An Office editor needs its format's engine and the fonts next: fetch them alongside its code.
  const engineKind = warmEngine ? engineKindOf(kind) : null
  if (engineKind) void import('../engine/preload').then((m) => m.startOfficeOpen(engineKind)).catch(() => {})
  return EDITOR_LOADERS[kind]().then((m) => {
    loadedEditors[kind] = m.default
    return m
  })
}
const BUILT_IN_EDITORS: Record<string, React.LazyExoticComponent<ComponentType<EditorProps>>> = Object.fromEntries(
  Object.keys(EDITOR_LOADERS).map((kind) => [kind, lazy(() => loadEditor(kind))]),
)
const PluginEditor = lazy(() => import('../plugins/PluginEditor'))
const editorFor = (kind: DocKind): ComponentType<EditorProps> => loadedEditors[kind] ?? BUILT_IN_EDITORS[kind] ?? PluginEditor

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
 */
export const EditorSlot = memo(function EditorSlot({ tab, active, pane }: EditorProps & { pane?: 'left' | 'right' }) {
  // Keep the same component when an editor finishes preloading, so the first edit cannot remount it.
  const Editor = useMemo(() => editorFor(tab.kind), [tab.kind])
  const visible = !!pane && !active
  // An agent can wake a tab nobody has looked at yet, to work in it.
  const woken = useWoken((s) => !!s[tab.id])
  const [shown, setShown] = useState(active || visible || woken)
  if ((active || visible || woken) && !shown) setShown(true)
  useEffect(() => {
    if (shown && tab.deferred) void ensureTabLoaded(tab.id)
    if (shown && !tab.deferred) editorShown(tab.id)
  }, [shown, tab.deferred, tab.id])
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
        (tab.deferred ? (
          <CenterState spinner />
        ) : (
          <EditorBoundary key={tab.loadId} name={tab.title} tabId={tab.id} kind={tab.kind}>
            <Suspense fallback={<CenterState spinner />}>
              <Editor key={tab.loadId} tab={tab} active={active} visible={visible} />
            </Suspense>
          </EditorBoundary>
        ))}
    </div>
  )
})
