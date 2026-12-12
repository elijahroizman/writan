// Word's text is painted, so iOS cannot provide selection handles for it.
// Keep scrolling native until a long press selects a word or a handle moves.
export function wordSelection(
  mount: HTMLElement,
  scroller: () => HTMLElement | null,
  point: (x: number, y: number) => { page: number; x: number; y: number },
  run: (command: { cmd: string; [key: string]: unknown }) => void,
) {
  let timer = 0,
    frame = 0,
    selecting = false
  let origin: Touch | undefined, finger: Touch | undefined
  let anchor: DOMRect | undefined
  let source: HTMLElement | undefined
  function reset() {
    source?.removeEventListener('touchmove', move)
    source?.removeEventListener('touchend', end)
    source?.removeEventListener('touchcancel', reset)
    source = undefined
    clearTimeout(timer)
    cancelAnimationFrame(frame)
    frame = 0
    selecting = false
    origin = finger = anchor = undefined
  }
  function start(e: TouchEvent) {
    reset()
    if (e.touches.length !== 1 || !(e.target instanceof Element) || e.target.closest('.wp-handle,input,textarea')) return
    // Repainting the page can detach the span where the drag started.
    source = e.target as HTMLElement
    source.addEventListener('touchmove', move, { passive: false })
    source.addEventListener('touchend', end, { passive: false })
    source.addEventListener('touchcancel', reset)
    const first = e.touches[0]
    origin = first
    const grip = e.target.closest('.wp-grip')
    if (grip) {
      anchor = mount.querySelector(grip.classList.contains('wp-start') ? '.wp-end' : '.wp-start')?.getBoundingClientRect()
      e.preventDefault()
      return
    }
    timer = window.setTimeout(() => {
      selecting = true
      run({ cmd: 'click', ...point(first.clientX, first.clientY), count: 2, extend: false })
    }, 340)
  }
  function update() {
    frame = 0
    const el = scroller()
    if (!finger || !el) return
    const bounds = el.getBoundingClientRect()
    const bottom = Math.min(bounds.bottom, window.visualViewport?.height ?? innerHeight) - 64
    const y = finger.clientY
    const before = el.scrollTop
    if (y > bottom - 24) el.scrollTop += Math.min(18, (y - bottom + 24) / 3)
    else if (y < bounds.top + 32) el.scrollTop -= Math.min(18, (bounds.top + 32 - y) / 3)
    run({ cmd: 'drag', ...point(finger.clientX, Math.max(bounds.top, Math.min(y, bottom))) })
    if (el.scrollTop !== before) frame = requestAnimationFrame(update)
  }
  function move(e: TouchEvent) {
    if (!origin) return
    if (e.touches.length !== 1 || !e.cancelable) return reset()
    const pt = e.touches[0]
    if (anchor) {
      run({ cmd: 'click', ...point(anchor.left + anchor.width / 2, anchor.top + anchor.height / 2), count: 1, extend: false })
      anchor = undefined
      selecting = true
    }
    if (!selecting) {
      if (Math.hypot(pt.clientX - origin.clientX, pt.clientY - origin.clientY) > 8) reset()
      return
    }
    e.preventDefault()
    finger = pt
    if (!frame) frame = requestAnimationFrame(update)
  }
  function end(e: TouchEvent) {
    if (selecting && e.cancelable) e.preventDefault()
    if (frame) {
      cancelAnimationFrame(frame)
      update()
    }
    reset()
  }
  mount.addEventListener('touchstart', start, { passive: false })
  return () => {
    reset()
    mount.removeEventListener('touchstart', start)
  }
}
