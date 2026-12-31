// First, so it reads what earlier launches saved before this one saves anything.
import './lib/analytics/launch'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import Root from 'virtual:app-shell'
import { startAppIcon } from './lib/app-icon'
import { startFrontendReload } from './lib/frontend'
import { stopWebMenu } from './lib/webMenu'
import { startAppearance } from './state/appearance'
import { collabHooks, getEditor, useWorkspace } from './state/workspace'
import { tabEngines, useArrivals, useCollab } from './collab/state'
import { useAi } from './state/ai'
import { setProvider } from './state/provider'
import { useSettings } from './state/settings'
import { useAgentsStatus } from './collab/agents/status'
import { defaultAnalyticsOn, flushAnalytics, setAnalytics, track, useAnalytics } from './state/analytics'
import { useUpdate } from './state/update'
import { setUpdateChannel } from './state/updateChannel'
import { isMac, isTauri, isWindows } from './lib/platform'
// Inter, the UI font where the system has no San Francisco (Windows, Linux). Only declares the
// faces; the files load only where the font stack reaches Inter, so never on a Mac.
import '@fontsource-variable/inter/opsz.css'
import './styles/app.css'

startAppearance()
startAppIcon()
startFrontendReload()
// A browser's menu is the browser's, and development needs Inspect.
if (isTauri && !import.meta.env.DEV) stopWebMenu()
// Windows and Linux hide the webview's scrollbars and draw ones like a Mac's (src/lib/scrollbars.ts),
// loaded on the first scroll or pointer movement. Firefox can't hide them per box, so keeps its own.
if (!isMac && CSS.supports('selector(::-webkit-scrollbar)')) {
  document.documentElement.classList.add('overlay-scrollbars')
  const start = (e: Event) => {
    document.removeEventListener('scroll', start, true)
    document.removeEventListener('pointermove', start, true)
    void import('./lib/scrollbars').then((m) => m.startOverlayScrollbars(e))
  }
  document.addEventListener('scroll', start, { capture: true, passive: true })
  document.addEventListener('pointermove', start, { capture: true, passive: true })
}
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
    __workspace: { useWorkspace, getEditor, collabHooks },
    __collab: { useCollab, useArrivals, tabEngines },
    __ai: { useAi, useAgentsStatus },
    __ask: { settings: (open: boolean) => useSettings.getState().setOpen(open, 'ai'), choose: setProvider },
    __analytics: { useAnalytics, setAnalytics, flushAnalytics, track, defaultAnalyticsOn },
    __updates: { useUpdate, setUpdateChannel },
    __writeRecovery: async () => (await import('./lib/recovery')).flushRecovery(),
    __loadFrontendAgentTestApi: () => import('./collab/agents/frontend'),
    __loadAgentCheckTestApi: () => import('./collab/agents/check'),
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
