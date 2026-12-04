import { Component, Suspense, type ReactNode } from 'react'

class ErrorCatch extends Component<{ fallback: ReactNode; onError?: (err: unknown) => void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() {
    return { failed: true }
  }
  componentDidCatch(err: unknown) {
    console.error(err)
    this.props.onError?.(err)
  }
  render() {
    return this.state.failed ? this.props.fallback : this.props.children
  }
}

/** Isolates an optional lazy chunk so a failed fetch degrades cleanly without unmounting the editor. */
export function LazyBoundary({
  fallback = null,
  errorFallback = fallback,
  onError,
  children,
}: {
  fallback?: ReactNode
  errorFallback?: ReactNode
  onError?: (err: unknown) => void
  children: ReactNode
}) {
  return (
    <ErrorCatch fallback={errorFallback} onError={onError}>
      <Suspense fallback={fallback}>{children}</Suspense>
    </ErrorCatch>
  )
}
