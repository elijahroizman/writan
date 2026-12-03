// On a phone or tablet the inspector is a sheet, too short to scroll through Text, Paragraph,
// Insert and the rest. This shows its sections as tabs instead, one at a time. The sections are
// the desktop's (components/ui.tsx `Section`); a section that appears for the selection (an
// image, a table) becomes a tab of its own. The tabs never scroll and are all one width, as iOS's
// segmented controls are. Up to five always show by name, the same name in both orientations: where
// they don't fit, each tab takes its name's width and shares out the rest, then the type gets a
// little smaller and the padding less, before anything is hidden. A name is never cut short. Only a sixth and later go under More, and then at least three show.
// A section with its own button in the pill (Word's Comments, PowerPoint's Insert) is no tab:
// asked for, it's the sheet.
import { ChevronDown } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { isSoloSection, useMobile } from './store'

/** How many tabs always show side by side on a phone, however tight. */
const SLOTS = 5

/** How the strip fits: one width each at 13 points, then each as wide as its name, then at 12 with less padding. */
type Fit = 'normal' | 'tight' | 'short'

/** Whether a section's title names tab `want`: titles can carry a count ("Comments · 2"). */
const named = (title: string, want: string | null) => !!want && (title === want || title.startsWith(`${want} ·`))

/** The top-level sections inside `root`, not the ones nested in another section. */
function sectionsIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('section.section')].filter((s) => !s.parentElement?.closest('section.section'))
}

export function SectionTabs({ kind, children }: { kind?: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const strip = useRef<HTMLDivElement>(null)
  const [slots, setSlots] = useState(SLOTS)
  const [fit, setFit] = useState<Fit>('normal')
  const [titles, setTitles] = useState<string[]>([])
  // The pill's + opens this sheet on Insert.
  const [active, setActive] = useState(() => useMobile.getState().inspectorTab)
  const [more, setMore] = useState(false)
  // Asked for while the sheet is already open (Comment in the pill): switch to it.
  const requested = useMobile((s) => s.inspectorTab)
  useEffect(() => {
    if (requested) setActive(requested)
    // Format asked for while a section of its own shows (Comments): back to the tabs.
    else if (isSoloSection(kind, activeRef.current)) setActive(null)
  }, [requested, kind])
  const activeRef = useRef(active)
  const titlesRef = useRef<string[]>([])
  const targetHeight = useRef<number | null>(null)
  const mountedRef = useRef(false)
  const lastActiveRef = useRef(active)
  activeRef.current = active

  const syncOverflow = () => {
    const el = box.current
    if (!el) return
    el.toggleAttribute('data-more-below', el.scrollHeight - el.scrollTop - el.clientHeight > 8)
  }

  /**
   * One steady height per sheet, as iOS keeps a sheet's detent when you switch segments: the
   * tallest of its tabs, up to a cap (mobile.css), so the title, Close and the tabs never move
   * under the finger and a shorter tab sits at the top with room under it. A section that's a
   * sheet of its own (Comments, PowerPoint's Insert) is measured alone. When the tallest tab is
   * taller than the cap, the sheet ends in the gap under the last of its cards that fits whole,
   * never through one, and the taller tabs scroll. It springs to a new height only when the tabs
   * themselves change (a selection adds Image or Table) or what they hold grows.
   */
  const measure = () => {
    const el = box.current
    if (!el) return
    // Sideways the inspector is a panel as tall as the screen allows: nothing to fit.
    if (document.documentElement.dataset.mobile === 'phone' && innerWidth > innerHeight) {
      targetHeight.current = null
      el.style.removeProperty('--m-tabs-height')
      syncOverflow()
      return
    }
    const before = el.getBoundingClientRect().height
    // Unsized, the box can't scroll: where it was scrolled to comes back after.
    const scrolled = el.scrollTop
    const prevTransition = el.style.transition
    // Measured without the spring, which would report where it is, not where it's going.
    el.style.transition = 'none'
    // The cap, as mobile.css works it out: the height it gives the box for a very tall tab.
    el.style.setProperty('--m-tabs-height', '100000px')
    const cap = el.getBoundingClientRect().height
    // Natural heights: with no height set, the box is as tall as the tab it shows. The other tabs
    // are measured laid out off to the side, unseen (so the one shown isn't touched and doesn't
    // fade in again), and the tallest sets the height.
    el.style.removeProperty('--m-tabs-height')
    const sections = sectionsIn(el)
    const shown = sections.find((s) => !s.hidden)
    const title = (s: HTMLElement) => s.querySelector('.section-title')?.textContent?.trim() ?? ''
    const group = shown && isSoloSection(kind, title(shown)) ? [] : sections.filter((s) => s !== shown && !isSoloSection(kind, title(s)))
    const boxTop = el.getBoundingClientRect().top - el.scrollTop
    const shownRect = shown?.getBoundingClientRect()
    // Where a tab's section starts in the box, and what's under it (the box's padding).
    const start = shownRect ? shownRect.top - boxTop : 0
    const shownNatural = el.scrollHeight
    const after = shownNatural - start - (shownRect?.height ?? 0)
    // The bottoms of a tab's cards, from the box's top, as if it were the one shown.
    const cardEnds = (section: HTMLElement | undefined) => {
      if (!section) return []
      const top = section.getBoundingClientRect().top
      return [...section.querySelectorAll<HTMLElement>(':scope > .section-body > *')].map((c) => c.getBoundingClientRect().bottom - top + start)
    }
    let natural = shownNatural
    let ends = cardEnds(shown)
    for (const section of group) {
      section.classList.add('m-tab-measure')
      section.style.width = `${shownRect?.width ?? el.clientWidth}px`
      const h = section.getBoundingClientRect().height
      if (start + h + after > natural) {
        natural = start + h + after
        ends = cardEnds(section)
      }
      section.classList.remove('m-tab-measure')
      section.style.removeProperty('width')
    }
    let height = natural
    if (natural > cap) {
      // The lowest of the tallest tab's cards that fits whole.
      const whole = ends.filter((b) => b > 0 && b + 12 <= cap)
      const fits = whole.length ? Math.max(...whole) + 12 : cap
      // Too little left (a long list): the cap, and the list scrolls under its fade.
      height = fits >= cap * 0.6 ? fits : cap
    }
    height = Math.round(Math.min(height, cap))
    // Avoid restarting an identical height animation when ResizeObserver fires mid-transition.
    if (mountedRef.current && targetHeight.current !== null && Math.abs(targetHeight.current - height) <= 1) {
      el.style.setProperty('--m-tabs-height', `${targetHeight.current}px`)
      el.style.transition = prevTransition
      el.scrollTop = scrolled
      syncOverflow()
      return
    }
    targetHeight.current = height
    if (!mountedRef.current || before <= 0) {
      mountedRef.current = true
      el.style.setProperty('--m-tabs-height', `${height}px`)
      void el.offsetHeight
      el.style.transition = ''
    } else {
      // From where it was, so the change springs (mobile.css), to its new height.
      el.style.setProperty('--m-tabs-height', `${Math.round(before)}px`)
      void el.offsetHeight
      el.style.transition = ''
      el.style.setProperty('--m-tabs-height', `${height}px`)
    }
    el.scrollTop = scrolled
    syncOverflow()
  }
  const measureRef = useRef(measure)
  measureRef.current = measure

  // Again once what loads late has come in, and whenever what the tab shows changes size.
  useEffect(() => {
    const el = box.current
    if (!el) return
    const timers = [300, 1000].map((ms) => window.setTimeout(() => measureRef.current(), ms))
    let frame = 0
    const resized = new ResizeObserver(() => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => measureRef.current())
    })
    const onScroll = () => syncOverflow()
    const onWinResize = () => measureRef.current()
    // Each section's content, which is what changes size (the sections themselves are hidden or not).
    const watch = () => {
      for (const child of el.children) resized.observe(child)
      for (const body of el.querySelectorAll(':scope > section.section > .section-body')) resized.observe(body)
    }
    watch()
    const added = new MutationObserver(watch)
    added.observe(el, { childList: true, subtree: true })
    el.addEventListener('scroll', onScroll, { passive: true })
    window.addEventListener('resize', onWinResize)
    return () => {
      timers.forEach(clearTimeout)
      cancelAnimationFrame(frame)
      resized.disconnect()
      added.disconnect()
      el.removeEventListener('scroll', onScroll)
      window.removeEventListener('resize', onWinResize)
    }
  }, [])

  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    if (lastActiveRef.current !== active) {
      lastActiveRef.current = active
      el.scrollTop = 0
    }
    const sync = () => {
      const sections = sectionsIn(el)
      const next = sections.map((s) => s.querySelector('.section-title')?.textContent?.trim() || 'More')
      // Selecting something adds its own tab in front (Image, Table, Text box): show it.
      const before = titlesRef.current
      if (before.length && next[0] && next[0] !== before[0] && !before.includes(next[0])) {
        activeRef.current = next[0]
        setActive(next[0])
      }
      titlesRef.current = next
      setTitles((prev) => (prev.length === next.length && prev.every((t, i) => t === next[i]) ? prev : next))
      // A section of its own shows alone when asked for; otherwise the tab asked for, or the first tab.
      const want = next.findIndex((t) => named(t, activeRef.current))
      const shown = want >= 0 ? want : Math.max(0, next.findIndex((t) => !isSoloSection(kind, t)))
      sections.forEach((s, i) => {
        const hide = i !== shown
        if (s.hidden !== hide) s.hidden = hide
      })
      // A tab shows its section open: one the desktop starts collapsed (File, Track changes) opens.
      const current = sections[shown]
      if (current?.classList.contains('collapsed')) current.querySelector<HTMLButtonElement>(':scope > .section-header button.section-title')?.click()
      // The sheet fits the tab it shows.
      measureRef.current()
    }
    sync()
    // Sections come and go with the selection; attribute changes (hiding them) aren't watched.
    const observer = new MutationObserver(sync)
    observer.observe(el, { childList: true, subtree: true })
    return () => observer.disconnect()
  }, [active])

  const solo = titles.find((t) => named(t, active) && isSoloSection(kind, t))
  const tabs = titles.filter((t) => !isSoloSection(kind, t))
  const current = tabs.find((t) => named(t, active)) ?? tabs[0]
  const overflow = tabs.length > slots
  const visible = overflow ? tabs.slice(0, slots - 1) : tabs
  const rest = overflow ? tabs.slice(slots - 1) : []
  const pick = (t: string) => {
    setActive(t)
    setMore(false)
  }

  // Every tab (up to five) with its name whole: one width each, then as wide as its name, then at
  // 12 points with less padding, measured as drawn. More only for a sixth and later.
  const key = `${tabs.join('\n')}|${current}|${solo ?? ''}`
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const el = strip.current
    if (!el) return
    const seen = new ResizeObserver(() => setWidth(el.clientWidth))
    seen.observe(el)
    return () => seen.disconnect()
  }, [tabs.length > 1 && !solo])
  // What the strip has to hold changed: start again from whole names at the usual size.
  const fitFor = useRef('')
  useLayoutEffect(() => {
    const el = strip.current
    if (!el) return
    const now = `${key}|${width}`
    if (fitFor.current !== now) {
      fitFor.current = now
      if (fit !== 'normal' || slots !== SLOTS) {
        setFit('normal')
        setSlots(SLOTS)
        return
      }
    }
    const clipped = [...el.querySelectorAll('button > span')].some((s) => s.scrollWidth > s.clientWidth + 0.5)
    if (!clipped) return
    if (fit === 'normal') setFit('tight')
    else if (fit === 'tight') setFit('short')
    else if (slots > 4 && tabs.length > 4) setSlots(4)
  })

  return (
    <div className="sidebar-scroll" data-tabbed="" data-more={more || undefined} data-solo={solo ? '' : undefined} ref={box}>
      {!solo && tabs.length > 1 && (
        <div className="m-tabs" role="tablist" ref={strip} data-fit={fit === 'normal' ? undefined : fit}>
          {visible.map((t) => (
            <button key={t} type="button" role="tab" aria-selected={t === current} onClick={() => pick(t)}>
              <span>{t}</span>
            </button>
          ))}
          {overflow && (
            <button type="button" role="tab" aria-selected={rest.includes(current)} aria-expanded={more} onClick={() => setMore(!more)}>
              <span>{rest.includes(current) ? current : 'More'}</span>
              <ChevronDown size={14} />
            </button>
          )}
        </div>
      )}
      {/* In the sheet's flow, not over it: the sheet grows to fit the list. */}
      {more && !solo && (
        <div className="m-tabs-more" role="menu">
          {rest.map((t) => (
            <button key={t} type="button" role="menuitem" aria-selected={t === current} onClick={() => pick(t)}>
              {t}
            </button>
          ))}
        </div>
      )}
      {children}
    </div>
  )
}
