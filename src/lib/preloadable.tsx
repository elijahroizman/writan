// A component in a chunk of its own, loaded the first time it shows. React.lazy would suspend
// there, and React holds a suspended boundary's content back for up to 300 ms before it shows it,
// so a panel opened from a shortcut came up a third of a second late. This renders nothing until
// the chunk is in, then shows the panel at once. `preload()` fetches the chunk ahead of time
// (when the pointer nears the button that opens it). A chunk that fails to load throws while
// rendering, for the error boundary around it.

import type { ComponentProps, ComponentType } from 'react'
import { useEffect, useState } from 'react'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function preloadable<T extends ComponentType<any>>(load: () => Promise<{ default: T }>) {
  let loaded: T | null = null
  let loading: Promise<T> | null = null
  const preload = () =>
    (loading ??= load().then(
      (m) => (loaded = m.default),
      (err: unknown) => {
        loading = null
        throw err
      },
    ))
  function Preloadable(props: ComponentProps<T>) {
    const [, setReady] = useState(false)
    const [error, setError] = useState<unknown>(null)
    useEffect(() => {
      // In between this render and now, the chunk may have come in: render again with it.
      if (loaded) return setReady(true)
      let live = true
      preload().then(
        () => live && setReady(true),
        (err: unknown) => live && setError(() => err),
      )
      return () => {
        live = false
      }
    }, [])
    if (error) throw error
    if (!loaded) return null
    const Component = loaded as ComponentType<ComponentProps<T>>
    return <Component {...props} />
  }
  return Object.assign(Preloadable, { preload })
}
