// On a phone or tablet the inspector is a sheet, too short to scroll through Text, Paragraph,
// Insert and the rest. This shows its sections as tabs instead, one at a time. The sections are
// the desktop's (components/ui.tsx `Section`); a section that appears for the selection (an
// image, a table) becomes a tab of its own. The tabs never scroll and are all one width, as iOS's
// segmented controls are: as many show as fit at that width with their names whole (four, or five
// short ones), and with more the last place is More, which lists the rest. A section with its own
// button in the pill (Word's Comments, PowerPoint's Insert) is no tab: asked for, it's the sheet.
import { ChevronDown } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { isSoloSection, useMobile } from './store'

/** How many tabs fit side by side on a phone. */
const SLOTS = 4

/** Whether a section's title names tab `want`: titles can carry a count ("Comments · 2"). */
const named = (title: string, want: string | null) => !!want && (title === want || title.startsWith(`${want} ·`))

/** The top-level sections inside `root`, not the ones nested in another section. */
function sectionsIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('section.section')].filter((s) => !s.parentElement?.closest('section.section'))
}

/** How wide `text` is in the font `el` draws its own text in. */
let ruler: CanvasRenderingContext2D | null = null
function textWidth(el: Element, text: string): number {
  ruler ??= document.createElement('canvas').getContext('2d')
  if (!ruler) return 0
  const cs = getComputedStyle(el)
  ruler.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`
  return ruler.measureText(text).width
}

export function SectionTabs({ kind, children }: { kind?: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const strip = useRef<HTMLDivElement>(null)
  const [slots, setSlots] = useState(SLOTS)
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
   * The sheet is the same width for every tab, but each tab sets its height: as tall as what it
   * shows, up to a cap (mobile.css), so a short tab (Insert, Comments) leaves the document its room.
   * It springs between heights as you switch. A tab taller than the cap scrolls, and the sheet
   * ends in the gap under the last card that fits whole, never through one.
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
    // Its natural height: with no height set, the box is as tall as the tab it shows.
    el.style.removeProperty('--m-tabs-height')
    const natural = el.scrollHeight
    let height = natural
    if (natural > cap) {
      // The bottoms of the shown tab's cards, from the box's top: the lowest one that fits whole.
      const top = el.getBoundingClientRect().top - el.scrollTop
      const section = sectionsIn(el).find((s) => !s.hidden)
      const cards = [...(section?.querySelectorAll<HTMLElement>(':scope > .section-body > *') ?? [])]
      const ends = cards.map((c) => c.getBoundingClientRect().bottom - top).filter((b) => b > 0 && b + 12 <= cap)
      const fits = ends.length ? Math.max(...ends) + 12 : cap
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

  // As many tabs as fit at one width with their names whole: four (five if short), or fewer with More.
  useLayoutEffect(() => {
    const fit = () => {
      const el = strip.current
      const button = el?.querySelector('button')
      if (!el || !button) return
      const cs = getComputedStyle(el)
      const inner = el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight)
      const gap = parseFloat(cs.columnGap) || 0
      const pad = 12
      const fits = (n: number) => {
        const over = tabs.length > n
        const names = over ? [...tabs.slice(0, n - 1), tabs.slice(n - 1).includes(current) ? current : 'More'] : tabs
        const each = (inner - gap * (names.length - 1)) / names.length
        return names.every((t, i) => textWidth(button, t) + pad + (over && i === names.length - 1 ? 16 : 0) <= each)
      }
      let n = Math.min(tabs.length, SLOTS + 1)
      while (n > 2 && !fits(n)) n--
      setSlots(n)
    }
    fit()
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [tabs.join('\n'), current, solo])

  return (
    <div className="sidebar-scroll" data-tabbed="" data-more={more || undefined} data-solo={solo ? '' : undefined} ref={box}>
      {!solo && tabs.length > 1 && (
        <div className="m-tabs" role="tablist" ref={strip}>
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
