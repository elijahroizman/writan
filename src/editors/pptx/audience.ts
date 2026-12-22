// The slideshow's own window, full screen on a second screen, while presenter view stays in
// Writan's (src-tauri/src/audience.rs). `window.open` makes both windows one page, so the slideshow
// is drawn into it with the same code, engine and pictures as anywhere else.

import type { SlidesEngine } from '../../engine/slides/engine'
import { isTauri } from '../../lib/platform'
import { addKeyframes } from './SlideSwap'

export interface Audience {
  window: Window
  /** What the slideshow is drawn in. */
  root: HTMLElement
  /** Runs when the slides moved into a new document: what listens to the window has to again. */
  onReload?: () => void
  close: () => void
}

/** The longest the slides stay hidden while the window's fonts load. */
const READY_MS = 250

/**
 * Opens the window, or answers null when there's no second screen. Call it straight from a click or
 * a key press: web views refuse a window opened later.
 */
export function openAudience(engine: SlidesEngine): Audience | null {
  // A browser can't put a window on another screen without asking first.
  if (!isTauri) return null
  let win: Window | null = null
  try {
    win = window.open('about:blank', 'writan-audience', 'popup')
    if (!win || win.closed) return null
    return fill(win, engine)
  } catch (e) {
    // A window this page can't draw into is no use.
    console.warn('Slideshow window', e)
    win?.close()
    return null
  }
}

/** A style sheet's rules, with the addresses in them written out: the other window has no address to start from. */
function rulesOf(sheet: CSSStyleSheet): string {
  const base = sheet.href ?? document.baseURI
  const text = [...sheet.cssRules].map((rule) => rule.cssText).join('\n')
  return text.replace(/url\("([^"]+)"\)/g, (_, url: string) => `url("${new URL(url, base).href}")`)
}

/** Makes the window's document ready to draw slides in, with `root` in it. The returned function stops keeping its styles. */
function prepare(win: Window, engine: SlidesEngine, root: HTMLElement): () => void {
  const doc = win.document
  doc.title = 'Slideshow'
  doc.body.style.cssText = 'margin:0;background:#000'
  // The rules themselves, so the first slide doesn't wait for style sheets to load again.
  const css = doc.createElement('style')
  css.textContent = [...document.styleSheets].filter((sheet) => sheet.href || (sheet.ownerNode as HTMLElement | null)?.dataset.viteDevId).map(rulesOf).join('\n')
  doc.head.append(css)
  addKeyframes(doc)
  const stopStyles = engine.styles.copyTo(doc)
  // The fonts this window has drawn with, so the first slide doesn't show in another one.
  root.style.visibility = 'hidden'
  doc.body.append(root)
  const fonts = [...document.fonts].filter((f) => f.status === 'loaded').map((f) => doc.fonts.load(`${f.style} ${f.weight.split(' ')[0]} 16px ${f.family}`))
  void Promise.race([Promise.allSettled(fonts), new Promise((done) => window.setTimeout(done, READY_MS))]).then(() => (root.style.visibility = ''))
  return stopStyles
}

function fill(win: Window, engine: SlidesEngine): Audience {
  const root = win.document.createElement('div')
  root.className = 'audience'
  let doc = win.document
  let stopStyles = prepare(win, engine, root)
  // The web view's own menu would show to everyone watching.
  root.addEventListener('contextmenu', (e) => e.preventDefault())
  // A web view can load the blank page once more after opening it, which drops what's drawn in it:
  // the slideshow moves into the new one.
  const watch = window.setInterval(() => {
    if (win.closed || win.document === doc || !win.document.body) return
    doc = win.document
    stopStyles()
    stopStyles = prepare(win, engine, root)
    audience.onReload?.()
  }, 50)

  // Loaded now, so closing is asked for at once: a late request could close the next show's window.
  const tauri = import('@tauri-apps/api/core')
  // Unplugging the screen moves its windows to the one that's left, over the presenter's.
  const screens = window.setInterval(async () => {
    const { invoke } = await tauri
    const left = await invoke<unknown[] | null>('plugin:window|available_monitors').catch(() => null)
    if (left?.length !== 1 || !open) return
    close()
    void invoke('plugin:window|set_focus', { label: 'main' }).catch(() => {})
  }, 1000)
  let open = true
  const close = () => {
    if (!open) return
    open = false
    window.clearInterval(watch)
    window.clearInterval(screens)
    window.removeEventListener('pagehide', close)
    stopStyles()
    win.close()
    // The web view leaves the closing to the app.
    void tauri.then(({ invoke }) => invoke('plugin:window|destroy', { label: 'audience' })).catch(() => {})
  }
  window.addEventListener('pagehide', close)
  const audience: Audience = { window: win, root, close }
  return audience
}
