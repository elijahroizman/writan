import { Bubbles, ChartArea, ChartBar, ChartCandlestick, ChartColumn, ChartLine, ChartNoAxesCombined, ChartPie, ChartRadar, ChartScatter, Donut, Mountain } from 'lucide-react'
import type { ChartType } from '../../engine/sheets/chartParts'

export const CHART_KINDS: { kind: ChartType; label: string; icon: React.ReactNode; needs?: string }[] = [
  { kind: 'column', label: 'Column', icon: <ChartColumn size={15} /> },
  { kind: 'bar', label: 'Bar', icon: <ChartBar size={15} /> },
  { kind: 'line', label: 'Line', icon: <ChartLine size={15} /> },
  { kind: 'area', label: 'Area', icon: <ChartArea size={15} /> },
  { kind: 'combo', label: 'Combo', icon: <ChartNoAxesCombined size={15} />, needs: 'A combo chart needs two or more series.' },
  { kind: 'pie', label: 'Pie', icon: <ChartPie size={15} /> },
  { kind: 'doughnut', label: 'Doughnut', icon: <Donut size={15} /> },
  { kind: 'scatter', label: 'Scatter', icon: <ChartScatter size={15} /> },
  { kind: 'bubble', label: 'Bubble', icon: <Bubbles size={15} />, needs: 'A bubble chart needs columns for x, y and size.' },
  { kind: 'stock', label: 'Stock', icon: <ChartCandlestick size={15} />, needs: 'A stock chart needs columns for high, low and close, in that order. Volume and open can come before them.' },
  { kind: 'radar', label: 'Radar', icon: <ChartRadar size={15} /> },
  { kind: 'surface', label: 'Surface', icon: <Mountain size={15} />, needs: 'A surface chart needs two or more series.' },
]

/** A PivotTable can't be plotted as points or prices, as in Excel. */
export const kindsFor = (pivot: boolean) => (pivot ? CHART_KINDS.filter((k) => !['scatter', 'bubble', 'stock'].includes(k.kind)) : CHART_KINDS)

/** Why a chart can't be of a kind. */
export const needsOf = (type: ChartType) => CHART_KINDS.find((k) => k.kind === type)?.needs ?? 'Select cells with numbers to chart, with their labels if they have any.'
