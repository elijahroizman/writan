import { create } from 'zustand'
import { isTauri } from '../lib/platform'
import { validPhrasing, type Phrasing } from './phrasing'

// What Living Documents asks Claude Haiku, through the person's own Claude Code
// (src-tauri/src/living.rs, whose prompt.md says what each field means). Haiku says which statements
// report which cells and how they read for other values. Everything after that is local.

export interface Question {
  numbers: { id: number; where: string; row?: string; column?: string; value: number; shown: string; opened?: number }[]
  text: [number, string][]
  check: number[]
  earlier?: { text: number; wording: Phrasing }[]
}
export type Answer = Phrasing & { text: number; number: number; quote: string }

/** Whether Haiku is reading, and why it last couldn't. */
export const useHaiku = create<{ reading: number; error: string | null }>(() => ({ reading: 0, error: null }))

/** Each question is a Claude Code process, so only this many run at once. */
const AT_ONCE = 2
const waiting: (() => void)[] = []
let running = 0

export async function askHaiku(question: Question): Promise<Answer[]> {
  if (!isTauri) throw new Error('Living Documents needs the desktop app.')
  useHaiku.setState(s => ({ reading: s.reading + 1 }))
  if (running >= AT_ONCE) await new Promise<void>(go => waiting.push(go))
  running++
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const { links } = JSON.parse(await invoke<string>('living_connect', { input: JSON.stringify(question) }))
    if (!Array.isArray(links)) throw new Error('Haiku gave no answer.')
    useHaiku.setState({ error: null })
    return links.filter((l: Answer) => validPhrasing(l) && typeof l.quote === 'string' && !!l.quote)
  } catch (err) {
    const said = String((err as Error)?.message ?? err)
    useHaiku.setState({ error: said === 'not-installed' ? 'Claude Code isn’t installed on this computer.' : `Claude Code couldn’t answer: ${said.slice(0, 200)}` })
    throw err
  } finally {
    running--
    waiting.shift()?.()
    useHaiku.setState(s => ({ reading: s.reading - 1 }))
  }
}
