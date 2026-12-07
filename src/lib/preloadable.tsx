// A lazy component that stops being lazy once its module is in. React.lazy suspends on every
// first mount, and React holds a suspended boundary's content back for up to 300 ms before it
// shows it, so a panel opened from a shortcut came up a third of a second late. After `preload()`
// (or a first render) has the module, this renders it straight away, without suspending.

import type { ComponentProps, ComponentType } from 'react'
import { lazy } from 'react'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function preloadable<T extends ComponentType<any>>(load: () => Promise<{ default: T }>) {
  let loaded: T | null = null
  let loading: Promise<{ default: T }> | null = null
  const preload = () =>
    (loading ??= load().then(
      (m) => ((loaded = m.default), m),
      (err: unknown) => {
        loading = null
        throw err
      },
    ))
  const Lazy = lazy(preload)
  function Preloadable(props: ComponentProps<T>) {
    const Component = (loaded ?? Lazy) as ComponentType<ComponentProps<T>>
    return <Component {...props} />
  }
  return Object.assign(Preloadable, { preload })
}
