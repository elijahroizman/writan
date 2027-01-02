// Questions and alerts. In the app on a Mac and Linux they're the system's own message boxes
// (src-tauri/src/message_box.rs). In a browser, on Windows, whose box stays white when Writan is dark,
// or if the system can't show one, components/Dialogs.tsx draws them. One shows at
// a time; the rest wait their turn.

import { create } from 'zustand'
import { isTauri, isWindows } from './platform'

export interface DialogButton {
  label: string
  value: string
  /** Enter presses it, unless it's also `danger`. */
  primary?: boolean
  danger?: boolean
  /** Takes focus first, and Enter presses it, instead of the primary button. */
  focus?: boolean
}

export interface DialogRequest {
  id: number
  kind: 'info' | 'warning' | 'error'
  title: string
  message?: string
  buttons: DialogButton[]
  /** What Escape or a click outside answers. */
  cancelValue: string
  /** It comes up by itself, maybe while the person types: a key answers it only once they've stopped. */
  unasked?: boolean
  /** Whether it's up to Writan to draw it. Until that's known, nothing shows. */
  drawn?: boolean
  resolve(value: string): void
}

/** How long nobody must have typed before a dialog that came up by itself takes a key. */
export const TYPING_PAUSE = 1000

export const useDialogs = create<{ queue: DialogRequest[] }>(() => ({ queue: [] }))

let nextId = 1

export function showDialog(request: Omit<DialogRequest, 'id' | 'resolve'>): Promise<string> {
  return new Promise((resolve) => {
    const entry: DialogRequest = { ...request, id: nextId++, resolve }
    useDialogs.setState((s) => ({ queue: [...s.queue, entry] }))
    if (useDialogs.getState().queue[0] === entry) void show(entry)
  })
}

/** Shows the question whose turn it is. */
async function show(entry: DialogRequest): Promise<void> {
  const value = await askSystem(entry)
  if (value !== null) return answerDialog(entry.id, value)
  useDialogs.setState((s) => ({ queue: s.queue.map((d) => (d.id === entry.id ? { ...d, drawn: true } : d)) }))
}

/** The answer from the system's message box, or null when there's none to show. */
async function askSystem({ kind, title, message, buttons, cancelValue, unasked }: DialogRequest): Promise<string | null> {
  if (!isTauri || isWindows) return null
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    if (!(await invoke('has_message_box'))) return null
    // Its keys are the system's, so typing can't be kept from it once it's up.
    if (unasked) await typingStops()
    return (await invoke<{ value: string } | null>('message_box', { request: { kind, title, message, buttons, cancelValue, unasked } }))?.value ?? null
  } catch (err) {
    console.warn('System message box', err)
    return null
  }
}

/** Resolves once nobody has pressed a key for a moment. */
function typingStops(): Promise<void> {
  return new Promise((resolve) => {
    const stop = () => {
      window.removeEventListener('keydown', again, true)
      resolve()
    }
    let timer = window.setTimeout(stop, TYPING_PAUSE)
    const again = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(stop, TYPING_PAUSE)
    }
    window.addEventListener('keydown', again, true)
  })
}

export function answerDialog(id: number, value: string): void {
  const entry = useDialogs.getState().queue.find((d) => d.id === id)
  if (!entry) return
  useDialogs.setState((s) => ({ queue: s.queue.filter((d) => d.id !== id) }))
  entry.resolve(value)
  const next = useDialogs.getState().queue[0]
  if (next) void show(next)
}

