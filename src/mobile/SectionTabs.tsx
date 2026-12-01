// On a phone or tablet the inspector is a sheet, too short to scroll through Text, Paragraph,
// Insert and the rest. This shows its sections as tabs instead, one at a time. The sections are
// the desktop's (components/ui.tsx `Section`); a section that appears for the selection (an
// image, a table) becomes a tab of its own.
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'

/** The top-level sections inside `root`, not the ones nested in another section. */
function sectionsIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('section.section')].filter((s) => !s.parentElement?.closest('section.section'))
}

export function SectionTabs({ children }: { children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const [titles, setTitles] = useState<string[]>([])
  const [active, setActive] = useState(0)
  const activeRef = useRef(active)
  activeRef.current = active

  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const sync = () => {
      const sections = sectionsIn(el)
      const next = sections.map((s) => s.querySelector('.section-title')?.textContent?.trim() || 'More')
      setTitles((prev) => (prev.length === next.length && prev.every((t, i) => t === next[i]) ? prev : next))
      const shown = Math.min(activeRef.current, sections.length - 1)
      sections.forEach((s, i) => {
        const hide = i !== shown
        if (s.hidden !== hide) s.hidden = hide
      })
    }
    sync()
    // Sections come and go with the selection; attribute changes (hiding them) aren't watched.
    const observer = new MutationObserver(sync)
    observer.observe(el, { childList: true, subtree: true })
    return () => observer.disconnect()
  }, [active])

  return (
    <div className="sidebar-scroll" data-tabbed="" ref={box}>
      {titles.length > 1 && (
        <div className="m-tabs" role="tablist">
          {titles.map((t, i) => (
            <button key={`${t}-${i}`} type="button" role="tab" aria-selected={i === Math.min(active, titles.length - 1)} onClick={() => setActive(i)}>
              {t}
            </button>
          ))}
        </div>
      )}
      {children}
    </div>
  )
}
