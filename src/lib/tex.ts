// The system's TeX, for LaTeX documents: checking whether it's installed, compiling, and
// installing it (src-tauri/src/tex.rs). Writan doesn't ship TeX; it offers to install it (MacTeX,
// MiKTeX or TeX Live, through Homebrew, winget or apt where those are there), or says how to, when
// LaTeX is turned on and there's none, and to remove it again when LaTeX is turned off. What's showing
// is in src/state/tex.ts, which the app needs at startup; this loads when TeX is needed.

import type { TexProject, TexResult, TexService, TexStatus } from '../editors/latex/types'
import { track } from '../state/analytics'
import { setLatexOff } from '../state/latex'
import { texTestHook, useTex, type InstallProgress, type InstallVariant } from '../state/tex'
import { useWorkspace } from '../state/workspace'
import { confirmDialog, dirname, isLinux, isMac, isTauri, isWindows, listen } from './platform'

const invoke = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

const NONE: TexStatus = { installed: false, engines: [] }
let closed: ((status: TexStatus) => void)[] = []
let turnOff: ((proceed: boolean) => void) | null = null

/** Asks whether TeX is installed, and which engines it has. */
export async function refreshTex(): Promise<TexStatus> {
  const hook = texTestHook()
  const status = hook ? await hook.status() : isTauri ? await invoke<TexStatus>('tex_status').catch(() => NONE) : NONE
  useTex.setState({ status })
  return status
}

/** Shows the install offer; resolves with the status once it closes. */
export function offerTexInstall(): Promise<TexStatus> {
  useTex.setState({ offer: true, error: null })
  return new Promise((resolve) => closed.push(resolve))
}

export async function installTex(variant: InstallVariant): Promise<void> {
  if (useTex.getState().installing) return
  useTex.setState({ installing: { stage: 'download', received: 0, total: 0 }, error: null })
  let stop = () => {}
  try {
    stop = await listen<InstallProgress>('tex-progress', (payload) => useTex.setState({ installing: payload }))
    const status = await invoke<TexStatus>('tex_install', { variant })
    useTex.setState({ status })
    if (status.installed) closeTexOffer()
    // If the offer was hidden while installing, it comes back to say what went wrong.
    else useTex.setState({ error: 'TeX installed, but Writan can’t find it. Restart Writan and try again.', offer: true })
  } catch (err) {
    useTex.setState({ error: String(err), offer: true })
  } finally {
    stop()
    useTex.setState({ installing: null })
  }
}

/** Hides the install offer. */
export function closeTexOffer(): void {
  // An install that's under way carries on; Settings › General shows how it's going.
  useTex.setState({ offer: false })
  const status = useTex.getState().status ?? NONE
  for (const resolve of closed) resolve(status)
  closed = []
}

/**
 * Asks to confirm turning LaTeX off and, if Writan can take TeX off
 * the computer, whether to do that too (it's off unless they tick it). Resolves false if they
 * cancel.
 */
function confirmTexTurnOff(): Promise<boolean> {
  // The question shows at once. Finding out how TeX was installed can take a while (winget is
  // slow to list packages), and turning LaTeX off never waits for it.
  useTex.setState({ removal: { method: null, checking: true, busy: false, error: null } })
  void (async () => {
    const hook = texTestHook()
    const status = await refreshTex()
    const method = !status.installed
      ? null
      : hook
        ? (hook.uninstallMethod?.() ?? null)
        : isTauri
          ? await invoke<string | null>('tex_uninstall_method').catch(() => null)
          : null
    const removal = useTex.getState().removal
    if (removal?.checking) useTex.setState({ removal: { ...removal, method, checking: false } })
  })()
  return new Promise((resolve) => (turnOff = resolve))
}

/** Turns LaTeX off, from Settings or the onboarding. Its tabs have to close first. */
export async function turnOffLatex() {
  const open = useWorkspace.getState().tabs.filter((t) => t.kind === 'latex')
  if (open.length) {
    const tabs = open.length === 1 ? `“${open[0].title}”` : `${open.length} tabs`
    const ok = await confirmDialog(`LaTeX can’t turn off while ${tabs} ${open.length === 1 ? 'is' : 'are'} open. Writan asks before closing anything with unsaved changes.`, {
      title: `Close ${tabs} and turn off LaTeX?`,
      okLabel: open.length === 1 ? 'Close tab' : 'Close tabs',
    })
    if (!ok) return
    for (const tab of open) if (!(await useWorkspace.getState().closeTab(tab.id))) return
  }
  if (await confirmTexTurnOff()) setLatexOff()
}

/** Answer the question `confirmTexTurnOff` is asking. */
export async function answerTexTurnOff(proceed: boolean, remove: boolean): Promise<void> {
  const removal = useTex.getState().removal
  if (!removal || removal.busy) return
  const finish = (value: boolean) => {
    useTex.setState({ removal: null })
    turnOff?.(value)
    turnOff = null
  }
  if (!proceed) return finish(false)
  // After a failed removal the button says "Turn off anyway": LaTeX goes off, the TeX stays.
  if (!remove || removal.error || !removal.method) return finish(true)
  useTex.setState({ removal: { ...removal, busy: true, error: null } })
  let stop = () => {}
  try {
    const hook = texTestHook()
    if (hook?.uninstall) useTex.setState({ status: await hook.uninstall() })
    else {
      stop = await listen<InstallProgress>('tex-progress', () => {})
      useTex.setState({ status: await invoke<TexStatus>('tex_uninstall') })
    }
    finish(true)
  } catch (err) {
    useTex.setState({ removal: { ...removal, busy: false, error: String(err) } })
  } finally {
    stop()
  }
}

/** What the install offer suggests on this system, unless `TexStatus.canInstall` says Writan can't install it. */
export const INSTALL_CHOICES: { variant: InstallVariant; name: string; size: string; hint: string }[] = isMac
  ? [
      { variant: 'mactex', name: 'MacTeX', size: '6.9 GB', hint: 'All of TeX Live. Any document compiles.' },
      { variant: 'basictex', name: 'BasicTeX', size: '140 MB', hint: 'The common packages. Others need adding with tlmgr.' },
    ]
  : isWindows
    ? [{ variant: 'miktex', name: 'MiKTeX', size: '140 MB', hint: 'Installs packages as documents need them. Just for you, no administrator needed.' }]
    : isLinux
      ? [
          { variant: 'texlive', name: 'TeX Live', size: 'about 1 GB', hint: 'Installed with apt. What documents commonly need, with XeTeX and LuaTeX. Asks for your password.' },
          { variant: 'texlive-basic', name: 'TeX Live, basics', size: 'about 400 MB', hint: 'Installed with apt. Just the basic packages; add others with apt.' },
        ]
      : []

function cancelledError() {
  const err = new Error('TeX compile cancelled')
  err.name = 'AbortError'
  return err
}

let nextGlobalReqId = 0

/** Compiles one at a time per tab; asking again while one runs cancels it and replaces any waiting request. */
export function texService(tabId: string, folder: () => string | null, job: () => string): TexService {
  interface QueuedCompile {
    id: number
    source: string
    engine: string
    project?: TexProject
    resolve: (result: TexResult) => void
    reject: (err: unknown) => void
  }
  let activeReqId = 0
  let pending: QueuedCompile | null = null
  /** The folder the last compile ran in. */
  let compiledIn: string | null = null
  // Compiles run after each pause in typing: count the first one per document.
  let counted = false

  const cancelNative = (requestId: number) => {
    if (requestId > 0 && isTauri && !texTestHook()) void invoke('tex_cancel', { key: tabId, requestId }).catch(() => {})
  }

  const runOne = async (req: QueuedCompile) => {
    activeReqId = req.id
    compiledIn = req.project ? dirname(req.project.path) : folder()
    try {
      const hook = texTestHook()
      if (hook) {
        req.resolve(await hook.compile(req.source, { engine: req.engine }))
        return
      }
      const reply = await invoke<ArrayBuffer>('tex_compile', {
        key: tabId,
        source: req.source,
        dir: req.project?.path ?? folder(),
        engine: req.engine,
        job: req.project?.title ?? job(),
        requestId: req.id,
      })
      const bytes = new Uint8Array(reply)
      const data = new DataView(reply)
      const pdfLength = data.getUint32(0, true)
      const fileLength = data.getUint32(4 + pdfLength, true)
      const text = new TextDecoder()
      req.resolve({
        pdf: pdfLength ? bytes.slice(4, 4 + pdfLength) : null,
        file: text.decode(bytes.subarray(8 + pdfLength, 8 + pdfLength + fileLength)),
        log: text.decode(bytes.subarray(8 + pdfLength + fileLength)),
      })
    } catch (err) {
      req.reject(err)
    } finally {
      if (activeReqId === req.id) activeReqId = 0
      const next = pending
      pending = null
      if (next) void runOne(next)
    }
  }

  return {
    status: () => refreshTex(),
    install: async () => {
      const status = await refreshTex()
      return status.installed ? status : offerTexInstall()
    },
    missingFiles: (files) => invoke('tex_missing_files', { files, dir: compiledIn ?? folder() }),
    installFiles: async (files) => {
      const names = new Intl.ListFormat('en').format(files.map((f) => f.replace(/\.sty$/, '')))
      const ok = await confirmDialog(`Writan gets ${files.length > 1 ? 'them' : 'it'} from CTAN with tlmgr, the package manager that came with your TeX. This may ask for your password.`, {
        title: `Install ${names}?`,
        okLabel: 'Install',
        kind: 'info',
      })
      if (!ok) return false
      await invoke('tex_install_files', { files })
      return true
    },
    cancel: () => {
      if (pending) {
        pending.reject(cancelledError())
        pending = null
      }
      if (activeReqId > 0) cancelNative(activeReqId)
    },
    compile: (source, { engine, project }) => {
      if (!counted) {
        counted = true
        track('feature_used', { feature: 'latex_compile', kind: 'latex' })
      }
      return new Promise<TexResult>((resolve, reject) => {
        const req: QueuedCompile = { id: ++nextGlobalReqId, source, engine, project, resolve, reject }
        if (activeReqId === 0) {
          void runOne(req)
          return
        }
        // Supersede any earlier waiting compile and immediately cancel the specific in-flight native request.
        if (pending) pending.reject(cancelledError())
        pending = req
        cancelNative(activeReqId)
      })
    },
  }
}

export const forgetTexBuild = (tabId: string) => void (isTauri && invoke('tex_forget', { key: tabId }).catch(() => {}))
