import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from 'react'

/** How long the caret shows and then hides, in ms. */
const SHOWN = 578
const HIDDEN = 472

/**
 * Blinks a caret while `input`, the field that takes its typing, has the keyboard. It shows without blinking for
 * a moment after `moved` changes. A timer does it because WebKit draws every frame while a CSS animation runs, even
 * one that changes twice a second. It hides the caret with `visibility`, which costs WebKit less than `opacity`.
 * Call what it returns to show the caret again where nothing it's given changes.
 */
export function useCaretBlink(caret: RefObject<HTMLElement | null>, input: RefObject<HTMLElement | null>, moved: unknown) {
  const restart = useRef(() => {})
  useEffect(() => {
    const field = input.current
    if (!field) return
    let timer = 0
    const stop = () => {
      window.clearTimeout(timer)
      if (caret.current) caret.current.style.visibility = ''
    }
    const show = (on: boolean) => {
      stop()
      if (!caret.current || document.hidden || !document.hasFocus() || document.activeElement !== field) return
      if (!on) caret.current.style.visibility = 'hidden'
      timer = window.setTimeout(show, on ? SHOWN : HIDDEN, !on)
    }
    const start = () => show(true)
    restart.current = start
    start()
    field.addEventListener('focus', start)
    field.addEventListener('blur', stop)
    document.addEventListener('visibilitychange', start)
    return () => {
      stop()
      restart.current = () => {}
      field.removeEventListener('focus', start)
      field.removeEventListener('blur', stop)
      document.removeEventListener('visibilitychange', start)
    }
  }, [caret, input])
  useLayoutEffect(() => restart.current(), [moved])
  return useCallback(() => restart.current(), [])
}
