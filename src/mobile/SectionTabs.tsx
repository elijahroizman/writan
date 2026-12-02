// On a phone or tablet the inspector is a sheet, too short to scroll through Text, Paragraph,
// Insert and the rest. This shows its sections as tabs instead, one at a time. The sections are
// the desktop's (components/ui.tsx `Section`); a section that appears for the selection (an
// image, a table) becomes a tab of its own. The tabs never scroll: up to four show, and with more
// the last place is More, which lists the rest.
import { ChevronDown } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useMobile } from './store'

/** How many tabs fit side by side on a phone. */
const SLOTS = 4

/** Whether a section's title names tab `want`: titles can carry a count ("Comments · 2"). */
const named = (title: string, want: string | null) => !!want && (title === want || title.startsWith(`${want} ·`))

/** The top-level sections inside `root`, not the ones nested in another section. */
function sectionsIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('section.section')].filter((s) => !s.parentElement?.closest('section.section'))
}

export function SectionTabs({ children }: { children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const [titles, setTitles] = useState<string[]>([])
  // The pill's + opens this sheet on Insert.
  const [active, setActive] = useState(() => useMobile.getState().inspectorTab)
  const [more, setMore] = useState(false)
  // Asked for while the sheet is already open (Comment in the pill): switch to it.
  const requested = useMobile((s) => s.inspectorTab)
  useEffect(() => {
    if (requested) setActive(requested)
  }, [requested])
  const activeRef = useRef(active)
  const titlesRef = useRef<string[]>([])
  /** The tabs the sheet's height was last measured for, and the tallest tab's height so far. */
  const measured = useRef('')
  const tallest = useRef(0)
  activeRef.current = active

  /**
   * The sheet is as tall as its tallest tab (up to a cap, mobile.css), and stays that tall while
   * it's open, so the tabs never move under the thumb as you switch. It only grows: a tab whose
   * content comes in late (fonts, comments) makes it taller once, never shorter.
   */
  const measure = () => {
    const el = box.current
    if (!el) return
    const sections = sectionsIn(el)
    const shown = sections.map((s) => s.hidden)
    el.style.removeProperty('--m-tabs-height')
    let most = tallest.current
    for (const s of sections) {
      sections.forEach((o) => (o.hidden = o !== s))
      most = Math.max(most, el.scrollHeight)
    }
    if (!sections.length) most = Math.max(most, el.scrollHeight)
    sections.forEach((s, i) => (s.hidden = shown[i]))
    tallest.current = most
    el.style.setProperty('--m-tabs-height', `${most}px`)
  }
  const measureRef = useRef(measure)
  measureRef.current = measure

  // Again once what loads late has come in, and whenever the tab that shows grows.
  useEffect(() => {
    const el = box.current
    if (!el) return
    const timers = [300, 1000].map((ms) => window.setTimeout(() => measureRef.current(), ms))
    let frame = 0
    const resized = new ResizeObserver(() => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        if (el.scrollHeight > tallest.current) measureRef.current()
      })
    })
    for (const child of el.children) resized.observe(child)
    const added = new MutationObserver(() => {
      for (const child of el.children) resized.observe(child)
    })
    added.observe(el, { childList: true })
    return () => {
      timers.forEach(clearTimeout)
      cancelAnimationFrame(frame)
      resized.disconnect()
      added.disconnect()
    }
  }, [])

  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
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
      const shown = Math.max(0, next.findIndex((t) => named(t, activeRef.current)))
      sections.forEach((s, i) => {
        const hide = i !== shown
        if (s.hidden !== hide) s.hidden = hide
      })
      // A tab shows its section open: one the desktop starts collapsed (File, Track changes) opens.
      const current = sections[shown]
      if (current?.classList.contains('collapsed')) current.querySelector<HTMLButtonElement>(':scope > .section-header button.section-title')?.click()
      // The sheet is as tall as its tallest tab, so its tabs stay put as you move between them.
      const key = next.join('\n')
      if (key !== measured.current) {
        measured.current = key
        measureRef.current()
      }
    }
    sync()
    // Sections come and go with the selection; attribute changes (hiding them) aren't watched.
    const observer = new MutationObserver(sync)
    observer.observe(el, { childList: true, subtree: true })
    return () => observer.disconnect()
  }, [active])

  const current = titles.find((t) => named(t, active)) ?? titles[0]
  // A fifth tab fits when the names are short (Image, Text, Paragraph, Insert, Comments).
  const slots = titles.length === SLOTS + 1 && titles.join('').length <= 34 ? SLOTS + 1 : SLOTS
  const overflow = titles.length > slots
  const visible = overflow ? titles.slice(0, slots - 1) : titles
  const rest = overflow ? titles.slice(slots - 1) : []
  const pick = (t: string) => {
    setActive(t)
    setMore(false)
  }
  return (
    <div className="sidebar-scroll" data-tabbed="" data-more={more || undefined} ref={box}>
      {titles.length > 1 && (
        <div className="m-tabs" role="tablist">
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
      {more && (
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
