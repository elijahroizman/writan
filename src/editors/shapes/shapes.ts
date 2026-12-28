// Office's preset shapes, in the groups, the order and by the names its own gallery has. A preset's name
// (`rightArrow`) is DrawingML's, the same in Word, Excel and PowerPoint.

import type { DrawTool } from '../../engine/freeform/freeform'

export interface ShapeChoice {
  preset: string
  label: string
  /** Which ends of a line have an arrowhead. */
  ends?: [boolean, boolean]
}

/** One that's drawn on the page (engine/freeform), and its picture in the gallery. */
export interface DrawnChoice {
  tool: DrawTool
  label: string
  icon: string
}

export interface ShapeGroup {
  label: string
  /** A new one is as wide as it's high, as most of these are meant to be. */
  square?: boolean
  shapes: ShapeChoice[]
  drawn?: DrawnChoice[]
}

const all = (list: Record<string, string>): ShapeChoice[] => Object.entries(list).map(([preset, label]) => ({ preset, label }))

export const LINES: ShapeGroup = {
  label: 'Lines',
  shapes: [
    { preset: 'line', label: 'Line' },
    { preset: 'straightConnector1', label: 'Arrow', ends: [false, true] },
    { preset: 'straightConnector1', label: 'Double arrow', ends: [true, true] },
    { preset: 'bentConnector3', label: 'Elbow' },
    { preset: 'bentConnector3', label: 'Elbow arrow', ends: [false, true] },
    { preset: 'bentConnector3', label: 'Elbow double arrow', ends: [true, true] },
    { preset: 'curvedConnector3', label: 'Curved line' },
    { preset: 'curvedConnector3', label: 'Curved arrow', ends: [false, true] },
    { preset: 'curvedConnector3', label: 'Curved double arrow', ends: [true, true] },
  ],
}

/** The lines that are drawn point by point or by hand, for where that can be done. */
export const DRAWN_LINES: DrawnChoice[] = [
  { tool: 'curve', label: 'Curve', icon: 'M0 12C1 2 5 0 7 5S11 14 13 11S16 4 18 2' },
  { tool: 'freeform', label: 'Freeform', icon: 'M3 1L10 4L16 1L18 13H7L0 9Z' },
  { tool: 'scribble', label: 'Scribble', icon: 'M0 8C3 1 7 0 6 6S1 13 4 13S9 2 12 2S9 13 12 12S15 7 18 9' },
]

export const SHAPE_GROUPS: ShapeGroup[] = [
  {
    label: 'Rectangles',
    shapes: all({
      rect: 'Rectangle',
      roundRect: 'Rounded rectangle',
      snip1Rect: 'One corner snipped',
      snip2SameRect: 'Top corners snipped',
      snip2DiagRect: 'Diagonal corners snipped',
      snipRoundRect: 'One corner snipped, one rounded',
      round1Rect: 'One corner rounded',
      round2SameRect: 'Top corners rounded',
      round2DiagRect: 'Diagonal corners rounded',
    }),
  },
  {
    label: 'Basic shapes',
    square: true,
    shapes: all({
      ellipse: 'Oval',
      triangle: 'Triangle',
      rtTriangle: 'Right triangle',
      parallelogram: 'Parallelogram',
      trapezoid: 'Trapezoid',
      diamond: 'Diamond',
      pentagon: 'Pentagon',
      hexagon: 'Hexagon',
      heptagon: 'Heptagon',
      octagon: 'Octagon',
      decagon: 'Decagon',
      dodecagon: 'Dodecagon',
      pie: 'Partial circle',
      chord: 'Chord',
      teardrop: 'Teardrop',
      frame: 'Frame',
      halfFrame: 'Half frame',
      corner: 'L-shape',
      diagStripe: 'Diagonal stripe',
      plus: 'Cross',
      plaque: 'Plaque',
      can: 'Cylinder',
      cube: 'Cube',
      bevel: 'Bevel',
      donut: 'Hollow circle',
      noSmoking: '“Not allowed” symbol',
      blockArc: 'Block arc',
      foldedCorner: 'Folded corner',
      smileyFace: 'Smiley face',
      heart: 'Heart',
      lightningBolt: 'Lightning bolt',
      sun: 'Sun',
      moon: 'Moon',
      cloud: 'Cloud',
      arc: 'Arc',
      bracketPair: 'Double bracket',
      bracePair: 'Double brace',
      leftBracket: 'Left bracket',
      rightBracket: 'Right bracket',
      leftBrace: 'Left brace',
      rightBrace: 'Right brace',
    }),
  },
  {
    label: 'Block arrows',
    shapes: all({
      rightArrow: 'Right arrow',
      leftArrow: 'Left arrow',
      upArrow: 'Up arrow',
      downArrow: 'Down arrow',
      leftRightArrow: 'Left-right arrow',
      upDownArrow: 'Up-down arrow',
      quadArrow: 'Four-way arrow',
      leftRightUpArrow: 'Left-right-up arrow',
      bentArrow: 'Bent arrow',
      uturnArrow: 'U-turn arrow',
      leftUpArrow: 'Left-up arrow',
      bentUpArrow: 'Bent-up arrow',
      curvedRightArrow: 'Curved right arrow',
      curvedLeftArrow: 'Curved left arrow',
      curvedUpArrow: 'Curved up arrow',
      curvedDownArrow: 'Curved down arrow',
      stripedRightArrow: 'Striped right arrow',
      notchedRightArrow: 'Notched right arrow',
      homePlate: 'Pentagon arrow',
      chevron: 'Chevron',
      rightArrowCallout: 'Right arrow callout',
      downArrowCallout: 'Down arrow callout',
      leftArrowCallout: 'Left arrow callout',
      upArrowCallout: 'Up arrow callout',
      leftRightArrowCallout: 'Left-right arrow callout',
      quadArrowCallout: 'Four-way arrow callout',
      circularArrow: 'Circular arrow',
    }),
  },
  {
    label: 'Equation shapes',
    square: true,
    shapes: all({ mathPlus: 'Plus sign', mathMinus: 'Minus sign', mathMultiply: 'Multiplication sign', mathDivide: 'Division sign', mathEqual: 'Equals sign', mathNotEqual: 'Not-equal sign' }),
  },
  {
    label: 'Flowchart',
    shapes: all({
      flowChartProcess: 'Process',
      flowChartAlternateProcess: 'Alternate process',
      flowChartDecision: 'Decision',
      flowChartInputOutput: 'Data',
      flowChartPredefinedProcess: 'Predefined process',
      flowChartInternalStorage: 'Internal storage',
      flowChartDocument: 'Document',
      flowChartMultidocument: 'Multidocument',
      flowChartTerminator: 'Terminator',
      flowChartPreparation: 'Preparation',
      flowChartManualInput: 'Manual input',
      flowChartManualOperation: 'Manual operation',
      flowChartConnector: 'Connector',
      flowChartOffpageConnector: 'Off-page connector',
      flowChartPunchedCard: 'Card',
      flowChartPunchedTape: 'Punched tape',
      flowChartSummingJunction: 'Summing junction',
      flowChartOr: 'Or',
      flowChartCollate: 'Collate',
      flowChartSort: 'Sort',
      flowChartExtract: 'Extract',
      flowChartMerge: 'Merge',
      flowChartOnlineStorage: 'Stored data',
      flowChartDelay: 'Delay',
      flowChartMagneticTape: 'Sequential access storage',
      flowChartMagneticDisk: 'Magnetic disk',
      flowChartMagneticDrum: 'Direct access storage',
      flowChartDisplay: 'Display',
    }),
  },
  {
    label: 'Stars and banners',
    square: true,
    shapes: all({
      irregularSeal1: 'Explosion, 8 points',
      irregularSeal2: 'Explosion, 14 points',
      star4: '4-point star',
      star5: '5-point star',
      star6: '6-point star',
      star7: '7-point star',
      star8: '8-point star',
      star10: '10-point star',
      star12: '12-point star',
      star16: '16-point star',
      star24: '24-point star',
      star32: '32-point star',
      ribbon2: 'Ribbon, up',
      ribbon: 'Ribbon, down',
      ellipseRibbon2: 'Curved ribbon, up',
      ellipseRibbon: 'Curved ribbon, down',
      verticalScroll: 'Vertical scroll',
      horizontalScroll: 'Horizontal scroll',
      wave: 'Wave',
      doubleWave: 'Double wave',
    }),
  },
  {
    label: 'Callouts',
    shapes: all({
      wedgeRectCallout: 'Speech bubble',
      wedgeRoundRectCallout: 'Rounded speech bubble',
      wedgeEllipseCallout: 'Oval speech bubble',
      cloudCallout: 'Thought bubble',
      borderCallout1: 'Line callout',
      borderCallout2: 'Bent line callout',
      borderCallout3: 'Double-bent line callout',
      accentCallout1: 'Line callout with accent bar',
      accentCallout2: 'Bent line callout with accent bar',
      accentCallout3: 'Double-bent line callout with accent bar',
      callout1: 'Line callout without border',
      callout2: 'Bent line callout without border',
      callout3: 'Double-bent line callout without border',
      accentBorderCallout1: 'Line callout with border and accent bar',
      accentBorderCallout2: 'Bent line callout with border and accent bar',
      accentBorderCallout3: 'Double-bent line callout with border and accent bar',
    }),
  },
]

/** The ones PowerPoint has for getting around a slideshow. */
export const ACTION_BUTTONS: ShapeGroup = {
  label: 'Action buttons',
  square: true,
  shapes: all({
    actionButtonBackPrevious: 'Back',
    actionButtonForwardNext: 'Forward',
    actionButtonBeginning: 'Beginning',
    actionButtonEnd: 'End',
    actionButtonHome: 'Home',
    actionButtonInformation: 'Information',
    actionButtonReturn: 'Return',
    actionButtonMovie: 'Movie',
    actionButtonDocument: 'Document',
    actionButtonSound: 'Sound',
    actionButtonHelp: 'Help',
    actionButtonBlank: 'Blank',
  }),
}
