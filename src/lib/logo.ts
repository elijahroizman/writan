// The Writan logo's shapes, in a 200 by 200 box. Logo (components/ui.tsx) draws them in the app,
// and lib/app-icon.ts draws them as the window and Dock icon when the theme tints the logo.

/** A W of three sheets: the left and right strokes, the gap cut around the middle sheet, and its two halves. */
export const LOGO_PATHS = {
  left: 'M45 56 H67 L93 148 H71 Z',
  right: 'M133 56 H155 L129 148 H107 Z',
  gap: 'M71 148 L89 88 H111 L129 148 H107 L100 124.7 L93 148 Z',
  front: 'M71 148 L89 88 H100 V124.7 L93 148 Z',
  back: 'M100 88 H111 L129 148 H107 L100 124.7 Z',
} as const

/** The custom properties lib/themeRuntime.ts sets from the theme's accent, and the brand's own colors when none is set. */
export const LOGO_SHADES = {
  left: ['--logo-left', '#7FAAFF'],
  right: ['--logo-right', '#2F66D8'],
  front: ['--logo-front', '#4F8CFF'],
  back: ['--logo-back', '#3B74EA'],
  paleRight: ['--logo-pale-right', '#D5E3FF'],
  paleFront: ['--logo-pale-front', '#F3F7FF'],
  paleBack: ['--logo-pale-back', '#BFD3FF'],
} as const
