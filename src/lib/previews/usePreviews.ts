import { useEffect, useRef, useState } from 'react'
import { HOME_TAB_ID, useWorkspace } from '../../state/workspace'

export type Shot = { url: string; width: number; height: number; at: number }

/**
 * The stored previews of the shown files, as object URLs. Read once Home shows (the store loads
 * lazily, off the startup path) and again when a preview changes while Home is in front; a
 * preview is never drawn here. A file whose kind is `dark` shows the one on a dark page, and either
 * shows while the other hasn't been drawn. URLs are revoked when replaced and when Home goes.
 */
export function usePreviews(shown: { path: string; kind: string }[], dark: (kind: string) => boolean): Map<string, Shot> {
  const front = useWorkspace((s) => s.activeId === HOME_TAB_ID)
  const [shots, setShots] = useState<Map<string, Shot>>(() => new Map())
  const [stale, setStale] = useState(0)
  const key = shown
    .filter((r) => r.kind !== 'folder')
    .map((r) => (dark(r.kind) ? 'd' : 'r') + r.path)
    .join('\n')
  const current = useRef(shots)
  current.current = shots

  useEffect(() => {
    if (!front || !key) return
    let live = true
    let unsubscribe = () => {}
    void import('./store')
      .then(async (store) => {
        if (!live) return
        unsubscribe = store.onPreviews(() => live && setStale((n) => n + 1))
        const files = key.split('\n').map((k) => ({ path: k.slice(1), dark: k[0] === 'd' }))
        const found = await store.getPreviews(files.map((f) => f.path))
        if (!live) return
        const before = current.current
        const next = new Map<string, Shot>()
        for (const { path, dark } of files) {
          const all = found.get(path)
          const real = all?.stamp ? all : undefined
          const p = dark ? (all?.dark ?? real) : (real ?? all?.dark)
          if (!p) continue
          const had = before.get(path)
          next.set(
            path,
            had && had.at === p.at
              ? had
              : { url: URL.createObjectURL(new Blob([p.bytes], { type: p.type })), width: p.width, height: p.height, at: p.at },
          )
        }
        for (const [path, had] of before) if (next.get(path) !== had) URL.revokeObjectURL(had.url)
        setShots(next)
      })
      .catch(() => {})
    return () => {
      live = false
      unsubscribe()
    }
  }, [front, key, stale])

  useEffect(() => () => current.current.forEach((s) => URL.revokeObjectURL(s.url)), [])
  return shots
}
