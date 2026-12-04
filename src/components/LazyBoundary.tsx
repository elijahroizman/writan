import { Component, Suspense, type ReactNode } from 'react'

class ErrorCatch extends Component<{ fallback: ReactNode; children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() {
    return { failed: true }
  }
  componentDidCatch(err: unknown) {
    console.error(err)
  }
  render() {
    return this.state.failed ? this.props.fallback : this.props.children
  }
}

/** Isolates an optional lazy chunk so a failed fetch degrades cleanly without unmounting the editor. */
export function LazyBoundary({
  fallback = null,
  errorFallback = fallback,
  children,
}: {
  fallback?: ReactNode
  errorFallback?: ReactNode
  children: ReactNode
}) {
  return (
    <ErrorCatch fallback={errorFallback}>
      <Suspense fallback={fallback}>{children}</Suspense>
    </ErrorCatch>
  )
}
