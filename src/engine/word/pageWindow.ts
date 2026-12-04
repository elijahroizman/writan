// Which pages of a Word document keep their frames and overlays mounted while it scrolls.

/**
 * The window of pages to mount, given the one mounted now (`win`), the pages on screen
 * (`first`..`last`) and how many there are: `null` while every page within `keep` of the screen is
 * already in it, so scrolling inside the window doesn't re-render, or else a new window reaching
 * `keep * 2` pages past the screen each way. Both ends are clamped to the document before they're
 * compared, or near either end the window would always "move" and re-render forever.
 */
export function pageWindow(win: readonly [number, number], first: number, last: number, count: number, keep: number): [number, number] | null {
  const [ws, we] = win
  if (Math.max(0, first - keep) < ws || Math.min(count - 1, last + keep) > we) {
    return [Math.max(0, first - keep * 2), Math.min(count - 1, last + keep * 2)]
  }
  return null
}
