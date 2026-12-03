// The phone UI in an ordinary browser (`?mobile=ios`), for design reviews and Figma imports. Each
// URL sets up one screen: `&screen=format&doc=Library Update.docx&tab=Paragraph`. It draws a status
// bar and a home indicator, and gives the page an iPhone's safe areas. Development and test builds
// only; see lib/platform.ts `isMobilePreview`.
import { askSaveChanges } from '../lib/platform'
import { useViewerState } from '../plugins/viewerState'
import { getEditor, HOME_TAB_ID, useWorkspace } from '../state/workspace'
import { useNewFile, useSharePanel, showJoinDialog } from '../state/modals'
import { useSettings } from '../state/settings'
import { useSetup } from '../state/setup'
import { isSoloSection } from './store'

const STATUS = `<span class="m-preview-time">9:41</span><i class="m-preview-island"></i><span class="m-preview-icons"><svg viewBox="0 0 18 12" width="18" height="12"><rect x="0" y="8" width="3" height="4" rx="1"/><rect x="5" y="6" width="3" height="6" rx="1"/><rect x="10" y="3" width="3" height="9" rx="1"/><rect x="15" y="0" width="3" height="12" rx="1"/></svg><svg viewBox="0 0 26 12" width="26" height="12"><rect x="0.5" y="0.5" width="22" height="11" rx="3.5" fill="none" stroke="currentColor" opacity=".5"/><rect x="2" y="2" width="19" height="8" rx="2"/><rect x="23.5" y="4" width="2" height="4" rx="1" opacity=".5"/></svg></span>`

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** Waits for the first element matching `selector`, for up to `ms`. */
async function element(selector: string, ms = 8000): Promise<HTMLElement | null> {
  const end = Date.now() + ms
  while (Date.now() < end) {
    const el = document.querySelector<HTMLElement>(selector)
    if (el) return el
    await wait(100)
  }
  return null
}

/** Every screen the preview can set up, for the gallery and for scripts that take screenshots. */
export const SCREENS: { id: string; title: string; query: string }[] = [
  { id: 'welcome', title: 'Welcome', query: 'screen=welcome' },
  { id: 'home', title: 'Home', query: 'screen=home' },
  { id: 'word', title: 'Word document', query: 'screen=doc&doc=Library Update.docx' },
  { id: 'format-text', title: 'Format: Text', query: 'screen=format&doc=Library Update.docx' },
  { id: 'format-paragraph', title: 'Format: Paragraph', query: 'screen=format&doc=Library Update.docx&tab=Paragraph' },
  { id: 'format-insert', title: 'Format: Insert', query: 'screen=format&doc=Library Update.docx&tab=Insert' },
  { id: 'outline', title: 'Outline', query: 'screen=outline&doc=Library Update.docx' },
  { id: 'share', title: 'Share', query: 'screen=share&doc=Library Update.docx' },
  { id: 'excel', title: 'Excel', query: 'screen=doc&doc=Q4 Budget.xlsx' },
  { id: 'powerpoint', title: 'PowerPoint', query: 'screen=doc&doc=Board Deck.pptx' },
  { id: 'pdf', title: 'PDF', query: 'screen=doc&doc=Lease.pdf' },
  { id: 'markdown', title: 'Markdown', query: 'screen=doc&doc=Trip notes.md' },
  { id: 'tabs', title: 'Side tabs', query: 'screen=tabs&doc=Library Update.docx&docs=sample' },
  { id: 'new', title: 'New', query: 'screen=new' },
  { id: 'join', title: 'Join', query: 'screen=join' },
  { id: 'camera', title: 'Camera', query: 'screen=camera' },
  { id: 'settings', title: 'Settings', query: 'screen=settings' },
  { id: 'confirm', title: 'Close without saving?', query: 'screen=confirm&doc=Library Update.docx' },
  { id: 'find', title: 'Find', query: 'screen=find&doc=Library Update.docx&find=library' },
  { id: 'unsaved', title: 'A new document to save', query: 'screen=unsaved' },
]

/** All the screens side by side, each live in a frame, to open full size or save as SVG. */
function gallery() {
  const page = document.createElement('div')
  page.className = 'm-gallery'
  const mode = new URLSearchParams(location.search).get('mobile') ?? 'ios'
  page.innerHTML = `<header><h1>Writan on iPhone</h1><p>Every screen, live from the app's code at iPhone 17 Pro size (402 × 874). To bring one into Figma as editable layers: open it full size, set the browser window (or the device toolbar in Chrome's developer tools) to 402 × 874, and capture the tab with the html.to.design Chrome extension, then import it with the html.to.design plugin in Figma.</p></header><main></main>`
  const main = page.querySelector('main')!
  for (const s of SCREENS) {
    const href = `?mobile=${mode}&${s.query}`
    const card = document.createElement('section')
    card.innerHTML = `<div class="m-gallery-frame"><iframe src="${href}" title="${s.title}" loading="lazy"></iframe></div><h2>${s.title}</h2><div class="m-gallery-actions"><a href="${href}" target="_blank" rel="noopener">Open full size</a></div>`
    main.append(card)
  }
  document.body.append(page)
  document.documentElement.dataset.gallery = ''
}

export async function startPreview() {
  const q = new URLSearchParams(location.search)
  if (q.get('screen') === 'gallery') return gallery()
  const root = document.documentElement
  root.dataset.preview = q.get('mobile') ?? 'ios'
  const status = document.createElement('div')
  status.className = 'm-preview-status'
  status.innerHTML = STATUS
  const home = document.createElement('div')
  home.className = 'm-preview-home'
  // Sideways, an iPhone hides the status bar and the Dynamic Island sits at one side.
  const island = document.createElement('i')
  island.className = 'm-preview-island-side'
  document.body.append(status, home, island)
  // A picture in front with its bars put away hides the status bar's time and icons, as iOS does
  // (native.ts); the island stays.
  const bare = () => {
    const next = !!useViewerState.getState()[useWorkspace.getState().activeId]?.chromeHidden
    status.toggleAttribute('data-hidden', next)
  }
  useWorkspace.subscribe(bare)
  useViewerState.subscribe(bare)

  const ws = useWorkspace.getState()
  ws.setThemeMode(q.get('theme') === 'light' ? 'light' : 'dark')
  const screen = q.get('screen') ?? 'home'
  if (screen === 'welcome') {
    useSetup.getState().show()
    root.dataset.previewReady = ''
    return
  }
  useSetup.getState().finish()

  // `&docs=sample`: a few documents open and a few more in Recent, as a phone in use has, for
  // the side tabs and Home. The one in `doc` opens last, in front.
  if (q.get('docs') === 'sample') {
    const at = (path: string) => `/dev-samples/${path}`
    await ws.openPaths([at('Q4 Budget.xlsx'), at('Trip notes.md')])
    const now = Date.now()
    const minutes = (n: number) => now - n * 60_000
    // Within Settings' default of three days, or launch forgets them (pruneRecents).
    useWorkspace.setState({
      recents: [
        { path: at('Trip notes.md'), kind: 'md', openedAt: minutes(4) },
        { path: at('Q4 Budget.xlsx'), kind: 'xlsx', openedAt: minutes(38) },
        { path: at('Board Deck.pptx'), kind: 'pptx', openedAt: minutes(60 * 26) },
        { path: at('Lease.pdf'), kind: 'pdf', openedAt: minutes(60 * 30) },
        { path: at('Harbour.jpg'), kind: 'image', openedAt: minutes(60 * 50) },
      ],
    })
  }

  const doc = q.get('doc')
  if (doc) {
    await ws.openPaths([`/dev-samples/${doc}`])
    // Let the editor lay out its pages before anything opens over them.
    await element('.workbench', 8000)
    await wait(1500)
  }
  const tab = useWorkspace.getState().tabs.find((t) => t.id === useWorkspace.getState().activeId)
  const { useMobile, openCamera } = await import('./MobileShell')
  switch (screen) {
    case 'format':
      // A section that's a sheet of its own (Word's Comments) opens as the pill's button opens it.
      if (tab && isSoloSection(tab.kind, q.get('tab'))) useMobile.setState({ inspectorTab: q.get('tab') })
      if (tab) ws.toggleRight(tab.kind, tab.id)
      break
    case 'outline':
      if (tab) ws.toggleLeft(tab.kind, tab.id)
      break
    case 'tabs':
      useMobile.setState({ side: true })
      break
    case 'share':
      if (tab) useSharePanel.setState({ tabId: tab.id })
      break
    case 'camera':
      openCamera()
      break
    case 'settings':
      useSettings.getState().setOpen(true, (q.get('page') as never) ?? undefined)
      break
    case 'new':
      useNewFile.getState().setOpen(true)
      break
    case 'join':
      showJoinDialog()
      break
    case 'home':
      ws.activate(HOME_TAB_ID)
      break
    case 'confirm':
      if (tab) void askSaveChanges(tab.title)
      break
    case 'find': {
      if (!tab) break
      getEditor(tab.id)?.find?.()
      const input = await element('.find-bar input')
      const query = q.get('find')
      if (input instanceof HTMLInputElement && query) {
        // Typed as a person would, so the editor searches.
        const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
        set?.call(input, query)
        input.dispatchEvent(new Event('input', { bubbles: true }))
        await wait(600)
      }
      break
    }
    case 'unsaved':
      ws.newDocument('docx')
      await element('.workbench', 8000)
      await wait(1500)
      break
  }
  // `&save=dirty`: the document has changes that aren't saved yet.
  const now = useWorkspace.getState().tabs.find((t) => t.id === useWorkspace.getState().activeId)
  // Asked whether to save changes: there are changes, and the header says so too.
  if (q.get('save') === 'dirty' || screen === 'unsaved' || screen === 'confirm') {
    if (now) ws.markDirty(now.id, true)
  }
  // A tab of the inspector sheet, by its name.
  const tabName = q.get('tab')
  if (tabName && !isSoloSection(now?.kind, tabName)) {
    await element('.m-tabs button')
    // A tab showing a short name (Rows) keeps its section's name as its label.
    const button = [...document.querySelectorAll<HTMLButtonElement>('.m-tabs button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === tabName)
    button?.click()
  }
  // The shell loads on its own (App.tsx, lazily): ready means it's on screen.
  await element('.m-shell', 20000)
  await wait(300)
  root.dataset.previewReady = ''
}
