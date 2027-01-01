// The window can be small: a narrow or short window on any system, or a Hyprland tile on Omarchy,
// down to a quarter of the screen. There the side panels give way before the document does: one
// that would leave the document less than DOC_MIN wide stays closed until it's asked for, without
// changing which panels are on for that kind of document.
import { create } from 'zustand'

/** The narrowest the document gets before a side panel gives way. */
export const DOC_MIN = 560
/** Below this the tab strip folds File, View and Help into one menu button, so a tab keeps room for its title. */
export const NARROW_TITLEBAR = 720
/** Below this height a presentation's speaker notes give way to the slide until they're asked for: a bigger slide matters more. */
export const SHORT_WINDOW = 720

type Side = 'left' | 'right'

interface TileFit {
  /** The window's width and height. */
  width: number
  height: number
  /** The panel last asked for, which stays when only one fits. */
  asked: Side | null
  /** The window's width when it was asked for. */
  askedWidth: number
  /** Per tab: the open panels that didn't fit and are hidden. */
  hidden: Record<string, { left: boolean; right: boolean }>
}

export const useTileFit = create<TileFit>(() => ({
  width: typeof window === 'undefined' ? 0 : window.innerWidth,
  height: typeof window === 'undefined' ? 0 : window.innerHeight,
  asked: null,
  askedWidth: 0,
  hidden: {},
}))

if (typeof window !== 'undefined') window.addEventListener('resize', () => useTileFit.setState({ width: window.innerWidth, height: window.innerHeight }))

/**
 * Which of the open panels show in a window `width` wide, with panels `leftW` and `rightW` wide.
 * Both show when the document keeps DOC_MIN. Otherwise one does: the one asked for last, else
 * whichever fits, the inspector first. A panel that doesn't fit on its own shows only when it was
 * the one asked for in a window at least this wide (`askedHere`): one asked for in a wider window
 * gives way when the window narrows.
 */
export function fitPanels(
  open: { left: boolean; right: boolean },
  width: number,
  leftW: number,
  rightW: number,
  asked: Side | null,
  askedHere = true,
): { left: boolean; right: boolean } {
  const room = (left: boolean, right: boolean) => width - (left ? leftW : 0) - (right ? rightW : 0) >= DOC_MIN
  if (room(open.left, open.right)) return open
  const fits = (side: Side) => open[side] && ((asked === side && askedHere) || room(side === 'left', side === 'right'))
  const keep: Side | null = asked && fits(asked) ? asked : fits('right') ? 'right' : fits('left') ? 'left' : null
  return { left: keep === 'left', right: keep === 'right' }
}

/**
 * For the sidebar and inspector toggles: true when the panel is on but hidden for room, in which
 * case asking for it shows it (and hides the other) instead of turning it off.
 */
export function showHidden(side: Side, tabId: string | undefined): boolean {
  const { hidden, width } = useTileFit.getState()
  useTileFit.setState({ asked: side, askedWidth: width })
  return !!tabId && !!hidden[tabId]?.[side]
}
