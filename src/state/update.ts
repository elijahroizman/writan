// What the update button shows, and when the app checks for updates. The checking, downloading
// and installing are in src/lib/updater.ts, which loads when the first check runs (10 seconds
// after launch), when the update panel opens, or when the update channel changes.

import { create } from 'zustand'
import { isDevCopy, isLinux, isTauri } from '../lib/platform'
import { onUpdateChannelChange } from './updateChannel'

const FIRST_CHECK = 10_000
const CHECK_EVERY = 4 * 60 * 60_000
const FEED_RETRY_DELAYS = [5_000, 30_000, 2 * 60_000]

export type UpdatePhase = 'idle' | 'checking' | 'downloading' | 'ready' | 'installing' | 'current' | 'error'

/**
 * How a Linux copy was installed: `manager` says apt, dnf or pacman is there, which is enough for a
 * nightly (it installs from its GitHub release), and `repo` says Writan's repository is there and on
 * as well, which a stable release comes from.
 */
export interface LinuxPackage {
  format: 'deb' | 'rpm' | 'pacman' | null
  manager: boolean
  repo: boolean
}

/** One GitHub release's notes. `releases` holds every release newer than this copy. */
export interface ReleaseEntry {
  version: string
  notes: string
  url: string
}

export interface UpdateState {
  phase: UpdatePhase
  open: boolean
  version: string | null
  notes: string
  releases: ReleaseEntry[]
  /** `releases` is incomplete: the page cap was hit or a later page failed. */
  truncated: boolean
  url: string | null
  publishedAt: string | null
  error: string | null
  /** Set on Linux after the first check. */
  linux: LinuxPackage | null
}

export const useUpdate = create<UpdateState>(() => ({
  phase: 'idle',
  open: false,
  version: null,
  notes: '',
  releases: [],
  truncated: false,
  url: null,
  publishedAt: null,
  error: null,
  linux: null,
}))

/**
 * Release builds on a Mac or Windows can download and install. On Linux apt, dnf or pacman install
 * new versions. Dev and the browser can still read the notes.
 */
export const updatesInstallable = isTauri && !import.meta.env.DEV && !isDevCopy && !isLinux

/** Release builds check on their own, but Writan Dev would replace itself with one; elsewhere only opening the panel checks. */
export const checksUpdates = isTauri && !import.meta.env.DEV && !isDevCopy

type Updater = typeof import('../lib/updater')
let updater: Updater | null = null
let loading: Promise<Updater> | null = null

/** Runs `use` with lib/updater.ts: at once when it's loaded, so its order with other calls holds. */
async function withUpdater<T>(use: (m: Updater) => T): Promise<Awaited<T>> {
  if (!updater) {
    loading ??= import('../lib/updater').catch((err: unknown) => {
      loading = null
      throw err
    })
    updater = await loading
  }
  return await use(updater)
}

const check = () =>
  void withUpdater((m) => m.checkForUpdates()).catch((err) => {
    console.warn('Update check failed', err)
    // The updater didn't load, so nothing will finish the check the panel says is running.
    if (useUpdate.getState().phase === 'checking' && !updater) useUpdate.setState({ phase: 'error', error: "Couldn't check for updates." })
  })

export function openUpdatePanel(): void {
  const { phase } = useUpdate.getState()
  const recheck = phase === 'idle' || phase === 'error' || phase === 'current'
  // Checking from the start: the panel opens before the updater has loaded to say so, and
  // shouldn't show the last result in the meantime.
  useUpdate.setState(recheck ? { open: true, phase: 'checking', error: null } : { open: true })
  if (recheck) check()
}

export function toggleUpdatePanel(): void {
  if (useUpdate.getState().open) {
    useUpdate.setState({ open: false })
    return
  }
  openUpdatePanel()
}

export function closeUpdatePanel(): void {
  useUpdate.setState({ open: false })
}

/**
 * Installs a downloaded update, or the Linux package that's ready. Nothing to install resolves at
 * once without loading the updater. With `restart`, the new version opens right away, and `keep`
 * runs just before this copy exits, to save the session for the new one or, on quitting, forget it.
 */
export function installUpdateIfReady({ restart, keep }: { restart: boolean; keep?: () => Promise<boolean> } = { restart: false }): Promise<void> {
  if (useUpdate.getState().phase !== 'ready') return Promise.resolve()
  return withUpdater((m) => m.installUpdate({ restart, keep }))
}

let stopChecks: (() => void) | null = null

/**
 * Checks 10 seconds after launch and every few hours after, retries a failed feed a few times, and
 * checks again when the update channel changes. Calling it again while it runs changes nothing.
 * Returns the stop.
 */
export function scheduleUpdateChecks(): () => void {
  if (stopChecks) return stopChecks
  // A new channel drops what the old one found and checks the new one (`channelChanged`). Before
  // the updater has loaded nothing was found, so it only checks where a check would run anyway.
  const unsubscribeChannel = onUpdateChannelChange(() => {
    if (useUpdate.getState().phase === 'installing') return
    if (!updater && !checksUpdates && !useUpdate.getState().open) return
    void withUpdater((m) => m.channelChanged()).catch((err) => console.warn('Update check failed', err))
  })
  if (!checksUpdates) {
    stopChecks = () => {
      unsubscribeChannel()
      stopChecks = null
    }
    return stopChecks
  }
  let attempts = 0
  let retry: number | undefined
  const unsubscribe = useUpdate.subscribe(({ phase }, prev) => {
    if (phase === prev.phase || !updatesInstallable) return
    window.clearTimeout(retry)
    if (phase === 'error' && prev.phase === 'checking') {
      const delay = FEED_RETRY_DELAYS[attempts++]
      if (delay !== undefined) retry = window.setTimeout(check, delay)
    } else if (phase !== 'checking') {
      attempts = 0
    }
  })
  const scheduledCheck = () => {
    attempts = 0
    check()
  }
  const first = window.setTimeout(scheduledCheck, FIRST_CHECK)
  const timer = window.setInterval(scheduledCheck, CHECK_EVERY)
  stopChecks = () => {
    unsubscribeChannel()
    unsubscribe()
    window.clearTimeout(retry)
    window.clearTimeout(first)
    window.clearInterval(timer)
    stopChecks = null
  }
  return stopChecks
}
