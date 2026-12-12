// Track a pull only while a sheet is at the start of its scroll range. Leave
// horizontal drags, pinch zoom, drawing and ordinary scrolling to WebKit.
export function installDismissal() {
  const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches
  let cancel: (() => void) | undefined
  function start(event: TouchEvent) {
    cancel?.()
    if (event.touches.length !== 1 || !(event.target instanceof Element)) return
    const target = event.target
    if (target.closest('canvas,input,textarea,select,.wp-grip,[contenteditable=true]')) return
    const panel =
      target.closest<HTMLElement>('.m-sheet,.pane,.m-camera,.m-find,.signature-dialog,.m-subpage,.menu,.dialog') ??
      target.closest('.m-backdrop')?.querySelector<HTMLElement>('.m-sheet') ??
      target.closest('.m-dismiss')?.parentElement?.querySelector<HTMLElement>('.pane')
    const dismiss = panel?.querySelector<HTMLButtonElement>('[data-dismiss],[aria-label="Close camera"],[aria-label="Close search"]')
    const escape = panel?.matches('.menu,.dialog')
    const input = document.activeElement
    const keyboard =
      !panel &&
      input instanceof HTMLElement &&
      input.matches('.wp-input,.formula-input,[contenteditable=true],textarea,input') &&
      target.closest('.mobile')
    if (!dismiss && !keyboard && !escape) return
    if ((target.closest('.m-scroll,.sidebar-scroll,.docx-viewport,.cm-scroller,.menu')?.scrollTop ?? 0) > 0) return
    const origin = event.touches[0],
      time = performance.now()
    let distance = 0
    function move(e: TouchEvent) {
      if (e.touches.length !== 1 || e.defaultPrevented) return stop()
      const dy = e.touches[0].clientY - origin.clientY
      const dx = e.touches[0].clientX - origin.clientX
      if (!distance && dy * dy + dx * dx < 36) return
      if (!distance && dy < Math.abs(dx) * 1.1) return stop()
      if (e.cancelable) e.preventDefault()
      distance = Math.max(0, dy)
      if (panel) panel.style.translate = '0 ' + distance + 'px'
    }
    function end(e: TouchEvent) {
      const complete = distance >= 66 || (distance > 30 && distance / (performance.now() - time) > 0.55)
      if (distance && e.cancelable) e.preventDefault()
      if (complete && panel && dismiss && !panel.matches('.pane') && !reduced()) {
        detach()
        const translate = panel.style.translate
        panel.style.translate = ''
        const release = panel.animate([{ translate }, { translate: '0 105%', opacity: 0.2 }], {
          duration: 155,
          easing: 'cubic-bezier(.3,.05,.5,1)',
          fill: 'forwards',
        })
        release.onfinish = () => {
          release.cancel()
          if (dismiss.isConnected) dismiss.click()
        }
        return
      }
      stop()
      if (complete) {
        if (dismiss) dismiss.click()
        else if (escape) window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
        else if (input instanceof HTMLElement) input.blur()
      }
    }
    function stop() {
      if (panel && panel.style.translate) {
        const translate = panel.style.translate
        panel.style.translate = ''
        if (!reduced()) panel.animate([{ translate }, { translate: '0 0' }], { duration: 150, easing: 'ease-out' })
      }
      detach()
    }
    function detach() {
      document.removeEventListener('touchmove', move)
      document.removeEventListener('touchend', end)
      document.removeEventListener('touchcancel', stop)
      cancel = undefined
    }
    cancel = stop
    document.addEventListener('touchmove', move, { passive: false })
    document.addEventListener('touchend', end, { passive: false })
    document.addEventListener('touchcancel', stop)
  }
  document.addEventListener('touchstart', start, { passive: true })
  return () => {
    cancel?.()
    document.removeEventListener('touchstart', start)
  }
}
