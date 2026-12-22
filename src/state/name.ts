// The person's name: on their comments and tracked changes, and to the people they share with.
// Asked for once, where it's first needed (components/NameDialog.tsx), and changed in Settings ›
// General. The web build keeps it in its cookie instead (web/cookies.ts).

import { create } from 'zustand'
import { isWeb } from '../lib/platform'
import { getCookie, NAME_COOKIE, setCookie } from '../web/cookies'

const KEY = 'workspace.name'
/** Where Writan 1.1 and earlier kept the name typed for comments, and the one typed for sharing. */
const OLD_KEYS = ['workspace.authorName', 'workspace.collabName']
export const MAX_NAME = 64

function load(): string {
  if (isWeb) return getCookie(NAME_COOKIE)?.trim() ?? ''
  try {
    const name = localStorage.getItem(KEY)
    if (name !== null) return name
    for (const key of OLD_KEYS) {
      const old = localStorage.getItem(key)?.trim()
      if (old) return old
    }
  } catch {
    // Not kept: it's asked for when it's needed.
  }
  return ''
}

interface NameState {
  /** Empty until they give one. */
  name: string
  /** What the name is being asked for, while it is. */
  asking: string | null
}

export const useName = create<NameState>(() => ({ name: load(), asking: null }))

export const personName = () => useName.getState().name

export function setPersonName(value: string) {
  const name = value.trim().slice(0, MAX_NAME).trim()
  useName.setState({ name })
  if (isWeb) return setCookie(NAME_COOKIE, name)
  try {
    localStorage.setItem(KEY, name)
  } catch {
    // Kept until Writan closes.
  }
}

let asked: Promise<string | null> | null = null
let answer: ((name: string | null) => void) | null = null

/** The person's name, asking for it if they haven't given one; null if they'd rather not. `why` finishes the question: what it's needed for. */
export function askName(why: string): Promise<string | null> {
  const name = personName()
  if (name) return Promise.resolve(name)
  asked ??= new Promise((resolve) => {
    answer = resolve
    useName.setState({ asking: why })
  })
  return asked
}

/** Answers the question on screen: a name, or null for Cancel. */
export function answerName(value: string | null) {
  if (value !== null) setPersonName(value)
  useName.setState({ asking: null })
  answer?.(personName() || null)
  asked = answer = null
}
