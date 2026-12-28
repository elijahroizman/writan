// The borders of a table's cells, for the controls that turn them on and off in Word and PowerPoint.

import { Columns2, PanelBottom, PanelLeft, PanelRight, PanelTop, Rows2 } from 'lucide-react'

export const SIDES = [
  ['top', 'Top border', PanelTop],
  ['bottom', 'Bottom border', PanelBottom],
  ['left', 'Left border', PanelLeft],
  ['right', 'Right border', PanelRight],
  ['insideH', 'Borders between rows', Rows2],
  ['insideV', 'Borders between columns', Columns2],
] as const
