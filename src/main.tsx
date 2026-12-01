// First, so it reads what earlier launches saved before this one saves anything.
import './lib/analytics/launch'
import { lazy, StrictMode, Suspense } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import { startAppIcon } from './lib/app-icon'
import { startAppearance } from './state/appearance'
import { getEditor, useWorkspace } from './state/workspace'
import { useChat, useCollab } from './collab/session'
import { useAi } from './state/ai'
import { useAgentsStatus } from './collab/agents/status'
import { defaultAnalyticsOn, flushAnalytics, setAnalytics, track, useAnalytics } from './state/analytics'
import { useUpdate } from './lib/updater'
import { setUpdateChannel } from './state/updateChannel'
import { isIOS, isMobile, isMobilePreview, isTauri, isWeb, isWindows } from './lib/platform'
import { stopWindowZoom } from './lib/pinch'
// Inter, the UI font where the system has no San Francisco (Windows, Linux). Only declares the
// faces; the files load only where the font stack reaches Inter, so never on a Mac.
import '@fontsource-variable/inter/opsz.css'
import './styles/app.css'

// Phones and tablets get their own shell around the editors (mobile/MobileShell.tsx).
if (isMobile) document.documentElement.dataset.mobile = innerWidth >= 700 && innerHeight >= 700 ? 'tablet' : 'phone'
// iOS scrolls the page up to keep a focused field above the keyboard, and the page is fixed to the
// screen, so nothing scrolls it back. Put it back once the keyboard goes.
if (isIOS) {
  const settle = () => requestAnimationFrame(() => (window.scrollY || window.scrollX) && window.scrollTo(0, 0))
  window.addEventListener('focusout', settle)
  window.visualViewport?.addEventListener('resize', settle)
}
startAppearance()
startAppIcon()
if (isTauri && isWindows) stopWindowZoom()

// Development helper: http://localhost:1420/?open=/dev-samples/Handbook.pdf opens files without a dialog.
// Also available in test builds (VITE_TEST_HOOKS=1 npm run build) for automated UI checks.
if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) {
  const paths = new URLSearchParams(location.search).getAll('open')
  if (paths.length) setTimeout(() => void useWorkspace.getState().openPaths(paths), 300)
  Object.assign(window, {
    __workspace: { useWorkspace, getEditor },
    __collab: { useCollab, useChat },
    __ai: { useAi, useAgentsStatus },
    __analytics: { useAnalytics, setAnalytics, flushAnalytics, track, defaultAnalyticsOn },
    __updates: { useUpdate, setUpdateChannel },
    __loadPdfOcrTestApi: async () => {
      const [pdfOcr, packs, toDocx, exporter, pdfClient, ocrClient, preprocess, catalog, convert, pdfEngine] =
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
          import('./editors/pdf/engine/client'),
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
        PdfEngine: pdfEngine.PdfEngine,
      }
    },
  })
}

// The phone UI in a browser, for design reviews (mobile/preview.ts).
if (isMobilePreview) void import('./mobile/preview').then((m) => m.startPreview())

// The web build for guests of a shared document has its own shell (web/WebApp.tsx).
const WebApp = isWeb ? lazy(() => import('./web/WebApp')) : null

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {WebApp ? (
      <Suspense fallback={null}>
        <WebApp />
      </Suspense>
    ) : (
      <App />
    )}
  </StrictMode>,
)
