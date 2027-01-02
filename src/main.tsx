// First, so it reads what earlier launches saved before this one saves anything.
import './lib/analytics/launch'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import Root from 'virtual:app-shell'
import { startAppIcon } from './lib/app-icon'
import { startFrontendReload } from './lib/frontend'
import { stopWebMenu } from './lib/webMenu'
import { startAppearance } from './state/appearance'
import { letAgentsIn } from './state/keptOut'
import { collabHooks, getEditor, sessionOf, useWorkspace, type DocTab } from './state/workspace'
import { tabEngines, useArrivals, useCollab } from './collab/state'
import { useAi } from './state/ai'
import { setProvider } from './state/provider'
import { useSettings } from './state/settings'
import { useAgentsStatus } from './collab/agents/status'
import { defaultAnalyticsOn, flushAnalytics, setAnalytics, track, useAnalytics } from './state/analytics'
import { useUpdate } from './state/update'
import { setUpdateChannel } from './state/updateChannel'
import { isTauri, isWindows, systemScrollbars } from './lib/platform'
// Inter, the UI font where the system has no San Francisco (Windows, Linux). Only declares the
// faces; the files load only where the font stack reaches Inter, so never on a Mac.
import '@fontsource-variable/inter/opsz.css'
import './styles/app.css'

startAppearance()
startAppIcon()
startFrontendReload()
// A browser's menu is the browser's, and development needs Inspect.
if (isTauri && !import.meta.env.DEV) stopWebMenu()
// Writan's own scrollbars (src/lib/scrollbars.ts) load on the first scroll or pointer movement.
let scrollbars: typeof import('./lib/scrollbars') | undefined
let scrollbarsFor: Event | undefined
const startScrollbars = (e: Event) => {
  const loading = scrollbarsFor !== undefined
  // A scroll while they load gets its bar too.
  if (!loading || e.type === 'scroll') scrollbarsFor = e
  if (loading) return
  void import('./lib/scrollbars').then(
    (m) => {
      document.removeEventListener('scroll', startScrollbars, true)
      document.removeEventListener('pointermove', startScrollbars, true)
      scrollbars = m
      m.startOverlayScrollbars(scrollbarsFor ?? e)
    },
    // Nothing else shows where a box scrolls, so a failed download is tried again.
    () => setTimeout(() => (scrollbarsFor = undefined), 5000),
  )
}
if (systemScrollbars) document.documentElement.dataset.scrollbars = 'system'
else for (const type of ['scroll', 'pointermove']) document.addEventListener(type, startScrollbars, { capture: true, passive: true })
// Before anything else listens: a panel closes on a press outside it, and its bar is outside it.
for (const type of ['pointerdown', 'mousedown', 'click']) window.addEventListener(type, (e) => scrollbars?.pressScrollbar(e), true)
if (isTauri && isWindows) {
  // WebView2's pinch zoom is on so a touchpad pinch reaches the page (`configure_webview2` in
  // src-tauri/src/lib.rs); documents take theirs in usePinchZoom, and this stops the rest.
  window.addEventListener('wheel', (e) => e.ctrlKey && e.preventDefault(), { passive: false })
  document.documentElement.style.touchAction = 'pan-x pan-y'
}

// Development helper: http://localhost:1420/?open=/dev-samples/Handbook.pdf opens files without a dialog.
// Also available in test builds (npm run build:test) for automated UI checks.
if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) {
  const paths = new URLSearchParams(location.search).getAll('open')
  if (paths.length) setTimeout(() => void useWorkspace.getState().openPaths(paths), 300)
  Object.assign(window, {
    __workspace: { useWorkspace, getEditor, collabHooks, letAgentsIn: (tab: DocTab, on: boolean) => letAgentsIn(tab, on, useWorkspace.getState().tabs, sessionOf) },
    __collab: { useCollab, useArrivals, tabEngines },
    __ai: { useAi, useAgentsStatus },
    __ask: { settings: (open: boolean) => useSettings.getState().setOpen(open, 'ai'), choose: setProvider },
    __analytics: { useAnalytics, setAnalytics, flushAnalytics, track, defaultAnalyticsOn },
    __updates: { useUpdate, setUpdateChannel },
    __writeRecovery: async () => (await import('./lib/recovery')).flushRecovery(),
    __loadFrontendAgentTestApi: () => import('./collab/agents/frontend'),
    __loadAgentCheckTestApi: () => import('./collab/agents/check'),
    __loadAgentToolsTestApi: () => import('./collab/agents/tools'),
    __loadPdfOcrTestApi: async () => {
      const [pdfOcr, packs, toDocx, exporter, pdfClient, ocrClient, preprocess, catalog, convert, convertClient, pdfToDocx, pdfEngine, pdfText, pdfScans, pdfFonts, wordEngine, picture] =
        await Promise.all([
          import('./lib/ocr/pdfOcr'),
          import('./lib/ocr/packs'),
          import('./lib/ocr/toDocx'),
          import('./lib/pdf/exporter'),
          import('./lib/pdf/client'),
          import('./lib/ocr/client'),
          import('./lib/ocr/preprocess'),
          import('./lib/ocr/catalog'),
          import('./lib/convert'),
          import('./lib/convertClient'),
          import('./lib/pdfToDocx'),
          import('./editors/pdf/engine/client'),
          import('./editors/pdf/text/model'),
          import('./editors/pdf/ocr'),
          import('./lib/pdf/fonts'),
          import('./engine/word/engine'),
          import('./collab/agents/picture'),
        ])
      return {
        pdfOcr,
        packs,
        toDocx,
        exporter,
        pdfClient,
        ocrClient,
        preprocess,
        catalog,
        convert,
        convertClient,
        pdfToDocx,
        PdfEngine: pdfEngine.PdfEngine,
        pdfText,
        pdfScans,
        pdfFonts,
        WordEngine: wordEngine.WordEngine,
        draw: picture.draw,
      }
    },
  })
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
)
