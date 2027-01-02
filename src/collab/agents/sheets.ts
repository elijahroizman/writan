// What an agent can do in a workbook: read cells with their formulas, and do what people do in
// the editor: write and clear cells, format them, size columns and rows, insert and delete rows
// and columns, merge cells, comment on them, set up pages for printing, make and change PivotTables, slicers and timelines, add, edit, move and delete charts, and add, rename, move and delete sheets. It can
// also see a sheet the way people do — cells, pictures and charts — to check how things look.

import { createElement } from 'react'
import { typeOf } from '../../engine/sheets/chartParts'
import { type CellComment, type CellCommentOp, type CellLink, type ChartSeries, type ChartView, type DefinedName, type ErrorView, fillPatch, type Group, PROTECTED, type SheetsEngine, type TablePatch, type TableView, type TrendView } from '../../engine/sheets/engine'
import { formatCode } from '../../engine/sheets/formatCode'
import { codesOf, joinSections, sectionsOf, sectionText, withText } from '../../engine/sheets/headerCodes'
import { type CommentsAs, type ErrorsAs, lineText, type PagePatch, type PageSetup } from '../../engine/sheets/pages'
import type { TextRun } from '../../engine/sheets/runs'
import { changePage, printedSetup } from '../../engine/sheets/setPage'
import type { PaintItem, PaintStyle } from '../../engine/paint'
import { columnName } from '../../lib/columnName'
import { addressFor } from '../../lib/linkAddress'
import { ALT, altArg, altNow, type Answer, type Args, bool, canvasPicture, clip, doc, found, foundAnswer, grouped, hexColor, int, need, num, pickedColor, plural, str, type Tool, ToolError, whileOpen } from './common'
import { CELL_FILL_ARG, cellFillOf } from './looks'
import { draw, drawOver, mark } from './picture'
import { describePivots, editPivot, PIVOT_TOOL } from './pivots'
import { describeSlicers, editSlicer, SLICER_TOOL } from './slicers'
import { addSheetPicture, addSheetShape, describeShapes, editSheetShape, NEW_SHAPE_TOOL, SHAPE_TOOL } from './sheetShapes'
import { describeSparks, editSparks, SPARK_TOOL } from './sparks'
import { pictureBytes, pictureType, scaledPicture } from './pictures'
import { toPngOrJpeg } from '../../lib/images/decode'

const sheet = { type: 'string', description: 'Default: the first sheet.' }
const range = { type: 'string', description: 'Cells like B3, or a range like A1:F40.' }
const chart = { type: 'integer', description: 'As read_document numbers them.' }
const CHART_KINDS = ['column', 'bar', 'line', 'area', 'combo', 'pie', 'doughnut', 'scatter', 'bubble', 'stock', 'radar', 'surface']
const CHART_LOOKS = ['plain', 'markers', 'filled', 'wireframe', 'contour', 'wireContour', 'shaded', 'pieOfPie', 'barOfPie']
const SERIES_KINDS = ['column', 'line', 'area', 'scatter']
const GROUPINGS = ['standard', 'stacked', 'percent']
const TRENDS = ['linear', 'exponential', 'logarithmic', 'polynomial', 'power', 'movingAverage']
const AMOUNTS = ['fixed', 'percent', 'deviation', 'standardError', 'custom']
const SIDES = ['both', 'plus', 'minus']
const chartKind = { type: 'string', enum: CHART_KINDS, description: 'combo: columns with the last series as a line, to change by series. bubble takes columns of x, y and size; stock takes high, low, close, with open or volume and open before them.' }
const COMMENT_ACTIONS = ['add', 'add_note', 'reply', 'edit', 'resolve', 'reopen', 'delete', 'show', 'hide']
const ERRORS: Record<string, ErrorsAs> = { shown: 'shown', blank: 'blank', dashes: 'dashes', na: 'notAvailable' }
const COMMENTS: Record<string, CommentsAs> = { none: 'none', at_end: 'atEnd', on_sheet: 'onSheet' }
const sheetName = { type: 'string', description: '1 to 31 characters, without \\ / ? * [ ] or :.' }

const BORDER_STYLES = ['thin', 'medium', 'thick', 'dashed', 'dotted', 'double']

export const SHEETS_TOOLS: Tool[] = [
  {
    name: 'write_cells',
    description: 'Excel: writes cells as a person types them: text, numbers, dates or formulas. "" empties a cell, and `clear` empties a range. A table grows to take in what goes right under or beside it, and a formula in an empty column of a table fills the column. Typing a value over a formula needs `confirm`. Returns what the cells show.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        cells: { type: 'object', additionalProperties: { type: 'string' }, description: 'Like { "A1": "Total", "B1": "=SUM(B2:B9)" }.' },
        clear: { type: 'string', description: 'A range to empty, like A1:F40.' },
        confirm: { type: 'boolean', description: 'Once you’re sure the formulas should go.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'format_cells',
    description: 'Excel: formats, merges or unmerges the cells in `range`. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        range,
        like: { type: 'string', description: 'Cells on the sheet to copy all the formatting of, conditional formatting too, before the rest. A block of them repeats over `range`, with its merged cells.' },
        part: { type: 'string', description: 'Formats only this part of the text in the one cell `range` names, like "2" in "H2O", everywhere it’s in it. With bold, italic, underline, strikethrough, superscript, subscript, font, size or color.' },
        bold: { type: 'boolean' },
        italic: { type: 'boolean' },
        underline: { type: 'boolean' },
        strikethrough: { type: 'boolean' },
        superscript: { type: 'boolean', description: 'With `part`.' },
        subscript: { type: 'boolean', description: 'With `part`.' },
        font: { type: 'string', description: 'Like "Arial".' },
        size: { type: 'number', description: 'In points.' },
        color: { type: 'string', description: 'Like "#1F4E79", or "" for automatic. Here and in fill and border_color, also the theme’s, like "accent1", "accent1+40" (40% lighter) or "tx1".' },
        fill: CELL_FILL_ARG,
        align: { type: 'string', enum: ['left', 'center', 'right', 'general'] },
        vertical_align: { type: 'string', enum: ['top', 'center', 'bottom'] },
        wrap: { type: 'boolean', description: 'Wrap text in the cell.' },
        shrink: { type: 'boolean', description: 'Shrink text to fit its cell.' },
        number_format: { type: 'string', description: 'Any code Excel has, like "$#,##0.00", "0%", "yyyy-mm-dd" or "0.0 \\"kg\\"".' },
        borders: { type: 'string', enum: ['all', 'outside', 'bottom', 'diagonal_up', 'diagonal_down', 'none'], description: 'Adds these. "none" takes all away.' },
        border_color: { type: 'string', description: 'For the borders added, or for those there are.' },
        border_style: { type: 'string', enum: BORDER_STYLES, description: 'The same.' },
        link: { type: 'string', description: 'A web or email address, or a place like "#Sheet2!A1". "" for none.' },
        merge: { type: 'boolean', description: 'true merges, keeping only the top-left cell’s content (the answer says what it dropped); false unmerges.' },
      },
      required: ['document', 'range'],
    },
  },
  {
    name: 'insert_rows_columns',
    description: 'Excel: inserts empty rows before `row`, or columns before `column`. Formulas adjust.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        row: { type: 'integer', description: 'A row number.' },
        column: { type: 'string', description: 'Like "C".' },
        count: { type: 'integer', description: 'Default 1.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'delete_rows_columns',
    description: 'Excel: deletes whole rows or columns. Formulas adjust.',
    inputSchema: {
      type: 'object',
      properties: { document: doc, sheet, rows: { type: 'string', description: 'Like "3:5".' }, columns: { type: 'string', description: 'Like "C:E".' } },
      required: ['document'],
    },
  },
  {
    name: 'resize_rows_columns',
    description: 'Excel: sets column widths and row heights, in pixels, and hides or shows columns and rows.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        columns: { type: 'string', description: 'Like "B:D".' },
        width: { type: ['number', 'string'], description: 'Pixels, or "auto" for the default.' },
        rows: { type: 'string', description: 'Like "3:10".' },
        height: { type: ['number', 'string'], description: 'Pixels, or "auto" for the default.' },
        hidden: { type: 'boolean', description: 'true hides the columns and rows given, false shows them.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'comment_cell',
    description: 'Excel: adds, answers, changes, resolves or deletes the comment on a cell. read_document lists them.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        cell: { type: 'string', description: 'Like "B3".' },
        action: { type: 'string', enum: COMMENT_ACTIONS, description: 'Default add. add_note adds the older kind, which can’t be answered. show and hide say whether a note always shows.' },
        text: { type: 'string', description: 'For add, add_note, reply and edit, which changes a note or your own last comment.' },
      },
      required: ['document', 'cell'],
    },
  },
  {
    name: 'group_rows_columns',
    description: 'Excel: groups rows or columns, so they fold away together, or ungroups them. A group can hold others, up to 7 deep. outline works on the whole sheet instead.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        rows: { type: 'string', description: 'Like "3:10".' },
        columns: { type: 'string', description: 'Like "B:D".' },
        group: { type: 'boolean', description: 'true puts them in a new group, false takes them out of their innermost one.' },
        folded: { type: 'boolean', description: 'Folds the group they’re in, or opens it.' },
        outline: { type: 'string', enum: ['clear'], description: 'Takes every group away.' },
        total_rows: { type: 'string', enum: ['above', 'below'], description: 'Where the row that adds a group up is.' },
        total_columns: { type: 'string', enum: ['left', 'right'], description: 'The same for columns.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'page_setup',
    description: 'Excel: changes how a sheet prints and exports to PDF, and returns its page setup. Give only what changes, or nothing to read it.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        paper: { type: 'string', enum: ['letter', 'legal', 'tabloid', 'a3', 'a4', 'a5'] },
        orientation: { type: 'string', enum: ['portrait', 'landscape'] },
        scale: { type: 'number', description: 'Percent, 10 to 400, instead of fitting to pages.' },
        fit_wide: { type: 'integer', description: 'Shrink to fit this many pages across, or 0 for as many as it takes.' },
        fit_tall: { type: 'integer', description: 'The same down.' },
        margins: { type: 'object', additionalProperties: { type: 'number' }, description: 'In inches: left, right, top, bottom, header and footer.' },
        print_area: { type: 'string', description: 'Like "A1:F40" or "A1:F40, H1:K9". "" prints the whole sheet.' },
        repeat_rows: { type: 'string', description: 'Rows on every page, like "1:2". "" for none.' },
        repeat_columns: { type: 'string', description: 'Columns on every page, like "A:A". "" for none.' },
        row_breaks: { type: 'array', items: { type: 'integer' }, description: 'The rows that start a page, like [21, 41]. Replaces those there are.' },
        column_breaks: { type: 'array', items: { type: 'string' }, description: 'The columns that start a page, like ["F"]. Replaces those there are.' },
        header: { type: 'object', additionalProperties: true, description: 'left, center and right, with &[Page], &[Pages], &[Date], &[Time], &[File], &[Path] and &[Tab] filled in. "" for none. For text that looks different, a list of parts, like [{ "text": "Sales", "bold": true, "italic": true, "underline": true, "strikethrough": true, "superscript": true, "size": 14, "font": "Arial", "color": "#C00000" }], or subscript. add_picture puts pictures in.' },
        footer: { type: 'object', additionalProperties: true, description: 'The same.' },
        gridlines: { type: 'boolean' },
        headings: { type: 'boolean', description: 'Print the column letters and row numbers.' },
        black_and_white: { type: 'boolean' },
        draft: { type: 'boolean', description: 'Print without pictures and charts.' },
        show_page_ends: { type: 'boolean', description: 'Draw lines on the sheet where pages end, for a person who has printed it or changed its page setup.' },
        errors: { type: 'string', enum: Object.keys(ERRORS), description: 'What prints for a formula’s error.' },
        comments: { type: 'string', enum: Object.keys(COMMENTS), description: 'Where comments print: on pages at the end, or on the sheet for notes that always show.' },
        center_horizontally: { type: 'boolean' },
        center_vertically: { type: 'boolean' },
      },
      required: ['document'],
    },
  },
  {
    name: 'add_chart',
    description: 'Excel: adds a chart of `range`, with labels in its first row and column, and returns its number.',
    inputSchema: { type: 'object', properties: { document: doc, sheet, range, kind: { ...chartKind, description: `Default column. ${chartKind.description}` } }, required: ['document', 'range'] },
  },
  {
    name: 'edit_chart',
    description: 'Excel: changes a chart’s titles, kind, stacking, legend, data, colors, position or alt text, and how each series is drawn: its kind, axis, trendlines and error bars. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        sheet,
        chart,
        title: { type: 'string', description: '"" removes it.' },
        x_title: { type: 'string', description: '"" removes it.' },
        y_title: { type: 'string', description: '"" removes it.' },
        second_title: { type: 'string', description: 'The second value axis’s. "" removes it.' },
        kind: chartKind,
        look: { type: 'string', enum: CHART_LOOKS, description: 'Radar: plain, markers or filled. Surface: plain, wireframe, contour or wireContour. Bubble: plain or shaded. Pie: plain, or pieOfPie or barOfPie for a second plot with the last few slices.' },
        volume: { type: 'boolean', description: 'Whether the first of a stock chart’s four series is volume, not the opening price.' },
        grouping: { type: 'string', enum: GROUPINGS, description: 'percent stacks to 100%.' },
        legend: { type: 'string', enum: ['none', 'right', 'bottom', 'top', 'left'], description: 'Where it goes.' },
        range: { type: 'string', description: 'Cells to plot, like Sheet2!A1:C7.' },
        colors: { type: 'array', items: { type: ['string', 'null'] }, description: 'Per series, like "#4472C4"; "" for automatic, null to leave it.' },
        series: {
          type: 'object',
          description: 'Changes one series. Lists replace the ones it has; [] removes them.',
          properties: {
            number: { type: 'integer', description: '1 is the first.' },
            kind: { type: 'string', enum: SERIES_KINDS, description: 'Makes a combination chart.' },
            grouping: { type: 'string', enum: GROUPINGS, description: 'Also of the others of its kind on its axis.' },
            second_axis: { type: 'boolean' },
            trendlines: {
              type: 'array',
              description: 'For series that aren’t stacked.',
              items: {
                type: 'object',
                properties: {
                  kind: { type: 'string', enum: TRENDS },
                  order: { type: 'integer', description: 'A polynomial’s highest power, 2 to 6, or how many points a moving average is of.' },
                  name: { type: 'string' },
                  forward: { type: 'number', description: 'How far it goes on, in categories or x values.' },
                  backward: { type: 'number' },
                  intercept: { type: 'number' },
                  equation: { type: 'boolean' },
                  r_squared: { type: 'boolean' },
                  color: { type: 'string' },
                },
                required: ['kind'],
              },
            },
            error_bars: {
              type: 'array',
              description: 'One, or one along each axis of a scatter or bubble chart.',
              items: {
                type: 'object',
                properties: {
                  amount: { type: 'string', enum: AMOUNTS, description: 'custom takes them from cells.' },
                  value: { type: 'number', description: 'The fixed amount, the percentage, or how many deviations.' },
                  plus: { type: 'string', description: 'Cells, like C2:C9.' },
                  minus: { type: 'string', description: 'Cells, like D2:D9.' },
                  sides: { type: 'string', enum: SIDES },
                  caps: { type: 'boolean' },
                  axis: { type: 'string', enum: ['x', 'y'] },
                  color: { type: 'string' },
                },
                required: ['amount'],
              },
            },
          },
          required: ['number'],
        },
        x: { type: 'number', description: 'In pixels.' },
        y: { type: 'number', description: 'In pixels.' },
        width: { type: 'number', description: 'In pixels.' },
        height: { type: 'number', description: 'In pixels.' },
        ...ALT,
      },
      required: ['document', 'chart'],
    },
  },
  {
    name: 'delete_chart',
    description: 'Excel: deletes a chart. The charts after it are numbered one lower.',
    inputSchema: { type: 'object', properties: { document: doc, sheet, chart }, required: ['document', 'chart'] },
  },
  {
    name: 'edit_sheet_table',
    description: 'Excel: changes one of the tables read_document lists: its name, along with every formula that has it, its style, which rows and columns stand out, or its alt text.',
    inputSchema: {
      type: 'object',
      properties: { document: doc, table: { type: 'string', description: 'Its name.' }, name: { type: 'string', description: 'Its new name.' },
        style: { type: 'string', description: 'Like "TableStyleMedium2" (Light1 to 21, Medium1 to 28, Dark1 to 11), or one of the workbook’s own. "" for none.' },
        header_row: { type: 'boolean' },
        total_row: { type: 'boolean', description: 'Needs an empty row under the table.' },
        banded_rows: { type: 'boolean' },
        banded_columns: { type: 'boolean' },
        first_column: { type: 'boolean', description: 'Makes it stand out.' },
        last_column: { type: 'boolean' },
        alt_text: ALT.alt_text },
      required: ['document', 'table'],
    },
  },
  PIVOT_TOOL,
  SLICER_TOOL,
  SPARK_TOOL,
  NEW_SHAPE_TOOL,
  SHAPE_TOOL,
  {
    name: 'edit_name',
    description: 'Excel: names a range or a formula for formulas to use, changes one of the names read_document lists, or deletes it.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        name: { type: 'string', description: 'Like "Sales".' },
        sheet: { type: 'string', description: 'The sheet it’s only for. Without one it’s for the whole workbook.' },
        refers_to: { type: 'string', description: 'Like "Sheet1!$A$1:$A$9" or "=0.2".' },
        rename_to: { type: 'string', description: 'Formulas that use it follow.' },
        delete: { type: 'boolean' },
      },
      required: ['document', 'name'],
    },
  },
  {
    name: 'add_sheet',
    description: 'Excel: adds a sheet at the end.',
    inputSchema: { type: 'object', properties: { document: doc, name: sheetName }, required: ['document'] },
  },
  {
    name: 'edit_sheet',
    description: 'Excel: renames or moves a sheet, or turns it right to left.',
    inputSchema: {
      type: 'object',
      properties: { document: doc, sheet: { type: 'string', description: 'Its name now.' }, name: { ...sheetName, description: `New name, ${sheetName.description}` }, to: { type: 'integer', description: 'Its new position.' }, right_to_left: { type: 'boolean', description: 'Column A at the right.' } },
      required: ['document', 'sheet'],
    },
  },
  {
    name: 'delete_sheet',
    description: 'Excel: deletes a sheet.',
    inputSchema: { type: 'object', properties: { document: doc, sheet: { type: 'string', description: 'Its name.' } }, required: ['document', 'sheet'] },
  },
]

function cellRef(ref: string): [number, number] {
  const m = /^\$?([A-Za-z]{1,3})\$?(\d{1,7})$/.exec(ref.trim())
  if (!m) throw new ToolError(`“${ref}” isn’t a cell like B3.`)
  return [Number(m[2]) - 1, columnIndex(m[1])]
}

function columnIndex(name: string): number {
  if (!/^[A-Za-z]{1,3}$/.test(name.trim())) throw new ToolError(`“${name}” isn’t a column like C.`)
  let col = 0
  for (const ch of name.trim().toUpperCase()) col = col * 26 + (ch.charCodeAt(0) - 64)
  return col - 1
}

export const refName = (r: number, c: number) => `${columnName(c)}${r + 1}`

/** A range like A1:F40 (or one cell), as rows and columns from 0. */
export function rangeOf(text: string): { r0: number; c0: number; r1: number; c1: number } {
  const [a, b = a] = text.split(':')
  const [r0, c0] = cellRef(a)
  const [r1, c1] = cellRef(b)
  return { r0: Math.min(r0, r1), c0: Math.min(c0, c1), r1: Math.max(r0, r1), c1: Math.max(c0, c1) }
}

/** "3" or "3:5" as rows from 0; "C" or "C:E" as columns. */
function span(text: string, rows: boolean): [number, number] {
  const [a, b = a] = text.split(':').map((s) => s.trim())
  const one = (s: string) => {
    if (rows) {
      if (!/^\d{1,7}$/.test(s) || Number(s) < 1) throw new ToolError(`“${s}” isn’t a row number like 3.`)
      return Number(s) - 1
    }
    return columnIndex(s)
  }
  const [x, y] = [one(a), one(b)]
  return [Math.min(x, y), Math.max(x, y)]
}

/** `at`, or an error when the sheet ends before it does. */
function inSheet(e: SheetsEngine, s: number, at: [number, number], rows: boolean): [number, number] {
  const last = e.geometryOf(s).info[rows ? 'rows' : 'cols'] - 1
  if (at[1] > last) throw new ToolError(`The sheet ends at ${rows ? `row ${last + 1}` : `column ${columnName(last)}`}.`)
  return at
}

export function sheetIndex(e: SheetsEngine, name: string | undefined): number {
  if (name === undefined) return e.sheets.findIndex((s) => !s.hidden)
  const i = e.sheets.findIndex((s) => s.name.toLowerCase() === name.toLowerCase())
  if (i < 0) throw new ToolError(`No sheet “${name}”. Sheets: ${e.sheets.map((s) => s.name).join(', ')}.`)
  return i
}

const cellOf = (e: SheetsEngine, s: number, r: number, c: number) => JSON.parse(e.doc.cell(s, r, c)) as { input: string; display: string; numberFormat?: string; formulaHidden?: boolean; merged?: boolean; link?: CellLink }

function cellText(e: SheetsEngine, s: number, r: number, c: number): string | null {
  const cell = cellOf(e, s, r, c)
  if (!cell.input && !cell.formulaHidden) return null
  const link = cell.link && !cell.link.formula && cell.link.address !== cell.display ? ` (links to ${cell.link.address})` : ''
  return cell.input.startsWith('=') ? `${refName(r, c)}: ${cell.input} → ${cell.display}${link}` : `${refName(r, c)}: ${cell.display}${link}`
}

const STACKED: Record<string, string> = { standard: '', stacked: 'stacked ', percentStacked: '100% stacked ' }

/** A trendline or error bars, in a few words. */
const describeTrend = (t: TrendView) => [`${t.kind === 'movingAverage' ? `moving average of ${t.order}` : `${t.kind} trendline`}${t.name ? ` “${t.name}”` : ''}`, ...(t.label ?? []), !t.points.length && 'not drawn, as its values can’t have one'].filter(Boolean).join(', ')
const describeErrors = (e: ErrorView) => `${e.x ? 'x ' : ''}error bars ${e.amount === 'custom' ? `from ${[e.plus, e.minus].filter(Boolean).join(' and ') || 'the file'}` : e.amount === 'standardError' ? 'of the standard error' : `of ${e.value}${{ fixed: '', percent: '%', deviation: ' standard deviations' }[e.amount]}`}${e.sides === 'both' ? '' : `, ${e.sides} only`}`

/** A chart as one line, numbered as view_document and edit_chart see it. */
function describeChart(c: ChartView, n: number): string {
  const type = typeOf(c)
  const parts = [`chart ${n}: ${type === 'combo' ? '' : STACKED[c.grouping]}${type === 'other' ? 'chart' : type}${c.variant === 'plain' ? '' : ` (${c.variant})`}`]
  if (c.range) parts.push(`of ${c.range}`)
  if (c.title) parts.push(`“${c.title}”`)
  // A bar chart's value axis runs along the bottom, so its X axis is the value one.
  const bar = c.kind === 'bar'
  const [x, y] = bar ? [c.valTitle, c.catTitle] : [c.catTitle, c.valTitle]
  if (x) parts.push(`x axis “${x}”`)
  if (y) parts.push(`y axis “${y}”`)
  if (c.secondTitle) parts.push(`second axis “${c.secondTitle}”`)
  parts.push(c.legend ? `legend ${c.legend}` : 'no legend')
  if (altNow(c.alt)) parts.push(altNow(c.alt))
  const own = (s: ChartSeries) => [
    type === 'combo' && `${STACKED[s.grouping]}${s.kind}`,
    s.second && 'second axis',
    ...(s.trends ?? []).map(describeTrend),
    ...(s.errors ?? []).map(describeErrors),
  ].filter(Boolean).join('; ')
  if (c.series.length) parts.push(`series ${c.series.map((s, i) => `${s.name || `${i + 1}`}${s.color ? ` #${s.color.replace('#', '')}` : ''}${own(s) ? ` (${own(s)})` : ''}`).join(', ')}`)
  return parts.join(', ')
}

/** a, b or c. */
const listed = (of: readonly string[]) => `${of.slice(0, -1).join(', ')} or ${of[of.length - 1]}`

/** What edit_chart's `series` asks for, as the engine takes it. */
function seriesPatch(asked: unknown, c: ChartView) {
  if (typeof asked !== 'object' || asked === null) throw new ToolError('series is an object like {"number": 2, "kind": "line"}.')
  const given = asked as Args
  const number = int(given, 'number')
  if (number === undefined || number < 1 || number > c.series.length) throw new ToolError(`series.number is 1 to ${c.series.length}.`)
  const one = (from: Args, key: string, of: readonly string[]) => {
    const v = str(from, key)
    if (v !== undefined && !of.includes(v)) throw new ToolError(`${key} is ${listed(of)}.`)
    return v
  }
  const list = (key: string) => {
    const v = given[key]
    if (v === undefined) return undefined
    if (!Array.isArray(v) || v.some((o) => typeof o !== 'object' || o === null)) throw new ToolError(`series.${key} is a list of objects; [] removes them.`)
    return v as Args[]
  }
  const cells = (key: string, from: Args) => {
    const ref = str(from, key)?.trim()
    if (ref && !/^(.+!)?\$?[a-z]{1,3}\$?\d+(:\$?[a-z]{1,3}\$?\d+)?$/i.test(ref)) throw new ToolError(`${key} is cells like C2:C9.`)
    return ref || undefined
  }
  const s = c.series[number - 1]
  const patch: Record<string, unknown> = { index: number - 1 }
  const kind = one(given, 'kind', SERIES_KINDS)
  if (kind !== undefined) patch.kind = kind
  const grouping = one(given, 'grouping', GROUPINGS)
  if (grouping !== undefined) patch.grouping = grouping === 'percent' ? 'percentStacked' : grouping
  const second = bool(given, 'second_axis')
  if (second !== undefined) patch.second = second
  const now = kind ?? s.kind
  const trends = list('trendlines')
  if (trends?.length && (!['column', 'bar', 'line', 'area', 'scatter', 'bubble'].includes(now) || (patch.grouping ?? s.grouping) !== 'standard')) throw new ToolError('Only series that aren’t stacked, of a column, bar, line, area, scatter or bubble chart, can have trendlines.')
  if (trends)
    patch.trends = trends.map((t) => ({
      kind: need(one(t, 'kind', TRENDS), 'the trendline’s kind'),
      order: int(t, 'order'),
      name: str(t, 'name'),
      forward: num(t, 'forward'),
      backward: num(t, 'backward'),
      intercept: num(t, 'intercept'),
      equation: bool(t, 'equation') ?? false,
      rSquared: bool(t, 'r_squared') ?? false,
      color: str(t, 'color') === undefined ? undefined : hexColor(str(t, 'color')!, 'The trendline’s color').toUpperCase(),
    }))
  const errors = list('error_bars')
  if (errors?.length && ['pie', 'doughnut', 'radar', 'surface'].includes(now)) throw new ToolError(`A ${now} chart can’t have error bars.`)
  if (errors)
    patch.errors = errors.map((e) => {
      const amount = need(one(e, 'amount', AMOUNTS), 'the error bars’ amount')
      const x = one(e, 'axis', ['x', 'y']) === 'x'
      if (x && !['scatter', 'bubble'].includes(now)) throw new ToolError('Only a scatter or bubble chart has error bars along x.')
      const [plus, minus] = [cells('plus', e), cells('minus', e)]
      if (amount === 'custom' && !plus && !minus) throw new ToolError('custom error bars take their amounts from the cells in plus and minus.')
      const color = str(e, 'color')
      return {
        x, amount, plus, minus,
        value: num(e, 'value') ?? { fixed: 1, percent: 5, deviation: 1 }[amount] ?? 0,
        sides: one(e, 'sides', SIDES) ?? 'both',
        caps: bool(e, 'caps') ?? true,
        color: color === undefined ? undefined : hexColor(color, 'The error bars’ color').toUpperCase(),
      }
    })
  if (Object.keys(patch).length === 1) throw new ToolError('Give what to change in the series: kind, grouping, second_axis, trendlines or error_bars.')
  return patch
}

/** Why a chart of these cells can't be of a kind. */
const cannotBe = (kind: string | undefined) =>
  ({
    bubble: 'A bubble chart takes columns of x, y and size.',
    stock: 'A stock chart takes three to five series: high, low and close, with open or volume and open before them.',
    surface: 'A surface chart takes two or more series.',
    combo: 'A combo chart takes two or more series.',
  })[kind ?? '']

/** A table as one line. */
const describeTable = (t: TableView) => [t.name, t.range, t.style, !t.header && 'no header row', t.total && 'with a total row', altNow(t.alt)].filter(Boolean).join(', ')

/** The chart numbered `n` on the sheet, or an error that says what's there. */
export function chartAt(e: SheetsEngine, s: number, n: number | undefined): ChartView {
  const charts = e.chartsOf(s)
  if (!charts.length) throw new ToolError(`“${e.sheets[s].name}” has no charts.`)
  if (n === undefined) throw new ToolError(`Give the chart’s number, 1${charts.length > 1 ? ` to ${charts.length}` : ''}.`)
  if (n < 1 || n > charts.length) throw new ToolError(`“${e.sheets[s].name}” has ${plural(charts.length, 'chart')}: chart is 1${charts.length > 1 ? ` to ${charts.length}` : ''}.`)
  return charts[n - 1]
}

/** A cell's comment as one line, or more when it has them. */
function describeComment(c: CellComment): string {
  const said = [c, ...c.replies].map((p) => `${p.author || 'Someone'}: ${p.text}`)
  return `- ${refName(c.row, c.col)}${c.note ? (c.look?.shown ? ' (note, always shows)' : ' (note)') : c.resolved ? ' (resolved)' : ''} ${said.join(' / ')}`
}

function commentCell(e: SheetsEngine, s: number, args: Args, author: string): Answer {
  const cell = need(str(args, 'cell'), 'the cell')
  const { r0: row, c0: col } = rangeOf(cell)
  const action = str(args, 'action') ?? 'add'
  if (!COMMENT_ACTIONS.includes(action)) throw new ToolError(`action is ${COMMENT_ACTIONS.join(', ')}.`)
  const there = () => e.commentsOf(s).find((c) => row >= c.row && row <= c.end[0] && col >= c.col && col <= c.end[1])
  const on = there()
  const adds = action === 'add' || action === 'add_note'
  const text = adds || action === 'reply' || action === 'edit' ? need(str(args, 'text'), 'the text') : ''
  if (adds && on) throw new ToolError(on.note ? `${cell} already has a note. Edit or delete it.` : `${cell} already has a comment. Reply to it.`)
  if (!adds && !on) throw new ToolError(`${cell} has no comment.`)
  let op: CellCommentOp
  if (!on) op = { do: 'add', row, col, note: action === 'add_note', author, text }
  else if (action === 'reply') op = { do: 'reply', on: on.id, author, text }
  else if (action === 'edit') {
    const own = on.note ? on : [on, ...on.replies].findLast((p) => p.author === author)
    if (!own) throw new ToolError(`None of the comments on ${cell} is yours. Reply instead.`)
    op = { do: 'edit', on: on.id, post: own.id === on.id ? undefined : own.id, text }
  } else if (action === 'delete') op = { do: 'delete', on: on.id }
  else if (action === 'show' || action === 'hide') op = { do: 'show', on: on.id, shown: action === 'show' }
  else op = { do: 'resolve', on: on.id, resolved: action === 'resolve' }
  const error = e.comment(s, op)
  if (error) throw new ToolError(error)
  selectRange(e, s, { r0: row, c0: col, r1: row, c1: col })
  const after = () => {
    const now = there()
    return now ? `\nNow: ${describeComment(now).slice(2)}` : ''
  }
  return { text: action === 'delete' ? `Deleted the ${on?.note ? 'note' : 'comment'} on ${cell}.` : 'Done.', after }
}

const groupList = (groups: Group[], rows: boolean) => {
  const name = (i: number) => (rows ? String(i + 1) : columnName(i))
  return groups.slice(0, 40).map((g) => `${name(g.start)}:${name(g.end)}${g.folded ? ' (folded)' : ''}`).join(', ')
}

export function readSheets(e: SheetsEngine, args: Args): string {
  const s = sheetIndex(e, str(args, 'sheet'))
  const g = e.geometryOf(s).info
  let { r0, c0, r1, c1 } = { r0: 0, c0: 0, r1: Math.min(g.content[0], 200) - 1, c1: Math.min(g.content[1], 52) - 1 }
  const want = str(args, 'range')
  if (want) ({ r0, c0, r1, c1 } = rangeOf(want))
  if ((r1 - r0 + 1) * (c1 - c0 + 1) > 20_000) throw new ToolError('That range is too big to read at once. Read up to 20,000 cells at a time, like A1:Z500.')
  const out = [`Sheets: ${e.sheets.map((x) => x.name).join(', ')}. Reading ${e.sheets[s].name}!${refName(r0, c0)}:${refName(Math.max(r0, r1), Math.max(c0, c1))}.`]
  for (let r = r0; r <= r1; r++) {
    const cells: string[] = []
    for (let c = c0; c <= c1; c++) {
      const t = cellText(e, s, r, c)
      if (t) cells.push(t)
    }
    if (cells.length) out.push(cells.join(' | '))
  }
  if (out.length === 1) out.push('(empty)')
  const hidden = (sizes: [number, number][], name: (i: number) => string) => {
    const runs: [number, number][] = []
    for (const [i, size] of sizes) {
      if (size !== 0) continue
      const last = runs.at(-1)
      if (last && last[1] === i - 1) last[1] = i
      else runs.push([i, i])
    }
    return runs.slice(0, 20).map(([a, b]) => `${name(a)}:${name(b)}`).join(', ') + (runs.length > 20 ? ' and more' : '')
  }
  if (e.protectionOf(s)) out.push('The sheet is protected: only its unlocked cells can be changed.')
  if (g.rtl) out.push('It goes right to left.')
  const [rowsOff, colsOff] = [hidden(g.heights, (i) => String(i + 1)), hidden(g.widths, columnName)]
  if (rowsOff) out.push(`Hidden rows: ${rowsOff}.`)
  if (g.restHidden) out.push(`Rows without content are hidden too, and every row after ${1 + (g.heights.findLast((h) => h[1] > 0)?.[0] ?? -1)}.`)
  if (colsOff) out.push(`Hidden columns: ${colsOff}.`)
  if (g.rowGroups) out.push(`Groups of rows: ${groupList(g.rowGroups, true)}.${g.summaryAbove ? ' Their totals are above them.' : ''}`)
  if (g.colGroups) out.push(`Groups of columns: ${groupList(g.colGroups, false)}.${g.summaryLeft ? ' Their totals are on the left.' : ''}`)
  const comments = e.commentsOf(s).filter((c) => c.end[0] >= r0 && c.row <= r1 && c.end[1] >= c0 && c.col <= c1)
  if (comments.length) out.push('', 'Comments:', ...comments.map(describeComment))
  const names = e.definedNames().filter((n) => n.sheet === null || n.sheet === s)
  if (names.length) out.push('', 'Names:', ...names.map((n) => `- ${describeName(e, n)}`))
  const tables = JSON.parse(e.doc.tables(s)) as TableView[]
  if (tables.length) out.push('', 'Tables:', ...tables.map((t) => `- ${describeTable(t)}`))
  const pivots = describePivots(e, s)
  if (pivots.length) out.push('', 'PivotTables:', ...pivots.map((p) => `- ${p}`))
  const slicers = describeSlicers(e, s)
  if (slicers.length) out.push('', 'Slicers and timelines:', ...slicers.map((p) => `- ${p}`))
  const sparks = describeSparks(e, s)
  if (sparks.length) out.push('', 'Sparklines:', ...sparks.map((p) => `- ${p}`))
  const shapes = describeShapes(e, s)
  if (shapes.length) out.push('', 'Pictures and shapes, back to front:', ...shapes.map((p) => `- ${p}`))
  const charts = e.chartsOf(s)
  if (charts.length) out.push('', 'Charts:', ...charts.map((c, i) => `- ${describeChart(c, i + 1)}`))
  return out.join('\n')
}

/** find_text in a workbook: each cell, on every sheet, that shows the text or has it in its formula. */
export function findInSheets(e: SheetsEngine, find: string, matchCase: boolean): string {
  let total = 0
  let looked = 0
  const places: string[] = []
  e.sheets.forEach((sheet, s) => {
    const [rows, cols] = e.geometryOf(s).info.content
    for (let r = 0; r < rows && looked < 400_000; r++) {
      for (let c = 0; c < cols && looked < 400_000; c++, looked++) {
        const cell = cellOf(e, s, r, c)
        if (!cell.input && !cell.formulaHidden) continue
        const hit = found(cell.display, find, matchCase) ?? (cell.input.startsWith('=') ? found(cell.input, find, matchCase) : null)
        if (!hit) continue
        total++
        places.push(`- ${sheet.name}!${cellText(e, s, r, c)}`)
      }
    }
  })
  const note = looked >= 400_000 ? '\n(The workbook is too big to search all of it; read_document a range to see the rest.)' : ''
  return foundAnswer(find, places, total) + note
}

/** Shows the agent where it worked, as people see a selection. */
function selectRange(e: SheetsEngine, s: number, r: { r0: number; c0: number; r1: number; c1: number }) {
  e.run({ cmd: 'select', sheet: s, anchor: [r.r0, r.c0], focus: [r.r1, r.c1] })
}

/** What cells show now, for the answer. */
const afterCells = (e: SheetsEngine, s: number, refs: [number, number][]) => () => {
  if (s >= e.sheets.length) return ''
  const shown = refs.slice(0, 40).map(([r, c]) => cellText(e, s, r, c) ?? `${refName(r, c)}: (empty)`)
  return `\nNow: ${shown.join(' | ')}${refs.length > 40 ? ` (and ${refs.length - 40} more)` : ''}`
}

/** Refuses to type a value over a formula, which would stop the cell from updating. */
function keepFormulas(e: SheetsEngine, s: number, entries: (readonly [[number, number], string])[]) {
  // A table takes in the rows written right under it, one after another, and fills in its formulas.
  const tables = (JSON.parse(e.doc.tables(s)) as TableView[]).map((t) => {
    const at = rangeOf(t.range)
    const rows = new Set(entries.flatMap(([[r, c], text]) => (text.trim() && c >= at.c0 && c <= at.c1 ? [r] : [])))
    let last = at.r1
    while (rows.has(last + 1)) last++
    return { ...at, last }
  })
  const over = entries.flatMap(([[r, c], given]) => {
    const text = given.trim()
    // An empty cell doesn't pass for a result.
    if (!text) return []
    const { input, formulaHidden, numberFormat } = cellOf(e, s, r, c)
    // Another formula takes its place, but in a cell formatted as text it would only be text.
    const typed = text.startsWith('=') && text !== '='
    const table = input ? undefined : tables.find((t) => c >= t.c0 && c <= t.c1 && r > t.r1 && r <= t.last)
    const asText = typed && (table ? cellOf(e, s, table.r1, c).numberFormat : numberFormat) === '@'
    if (typed && !asText) return []
    if (formulaHidden) return [`${refName(r, c)} (hidden)`]
    // Text can start with = too.
    if (input.startsWith('=') && e.cellText(s, r, c).text === undefined) return [`${refName(r, c)} ${clip(input)}${asText ? ' (formatted as text, which makes a formula typed there text)' : ''}`]
    const filled = table && e.doc.formulaUnder(s, r, c, table.r1 + 1)
    return filled ? [`${refName(r, c)} ${clip(filled)} (which its table fills in, so leave it out)`] : []
  })
  if (!over.length) return
  const list = `${over.slice(0, 40).join(' | ')}${over.length > 40 ? ` (and ${over.length - 40} more)` : ''}`
  throw new ToolError(`Nothing was written. Typed values would replace these formulas, and the cells would stop updating: ${list}. Write a formula instead, or change the cells it reads. If the values are meant to replace them, call again with confirm: true.`)
}

const PAPERS: Record<string, number> = { letter: 1, legal: 5, tabloid: 3, a3: 8, a4: 9, a5: 11 }

/** What page_setup was asked to change. */
const fail = (why: string): never => {
  throw new ToolError(why)
}

/** Text in a header, or a list of parts that look different, in Excel's codes. */
function headerCodes(was: string, given: unknown, normal: number): string {
  if (!Array.isArray(given)) return withText(was, String(given ?? ''))
  const runs = given.map((part: Record<string, unknown>): TextRun => {
    const color = part?.color === undefined ? undefined : hexColor(String(part.color), 'color').replace('#', '').toUpperCase()
    const size = part?.size === undefined ? undefined : Math.round(Number(part.size))
    if (size !== undefined && !(size >= 1 && size <= 409)) throw new ToolError('size is from 1 to 409 points.')
    return { text: String(part?.text ?? ''), look: { font: part?.font ? String(part.font) : undefined, size, bold: !!part?.bold, italic: !!part?.italic, underline: part?.underline ? 'single' : undefined, strike: !!part?.strikethrough, vert: part?.superscript ? 'super' : part?.subscript ? 'sub' : undefined, color } }
  })
  return codesOf(runs, normal)
}

function pagePatch(now: PageSetup, args: Args, normal: number): PagePatch {
  const patch: PagePatch = {}
  const paper = str(args, 'paper')?.toLowerCase()
  if (paper !== undefined) {
    if (!(paper in PAPERS)) throw new ToolError(`paper is ${Object.keys(PAPERS).join(', ')}.`)
    patch.paper = PAPERS[paper]
  }
  const orientation = str(args, 'orientation')
  if (orientation !== undefined) {
    if (!['portrait', 'landscape'].includes(orientation)) throw new ToolError('orientation is portrait or landscape.')
    patch.landscape = orientation === 'landscape'
  }
  const scale = num(args, 'scale')
  const [wide, tall] = [int(args, 'fit_wide'), int(args, 'fit_tall')]
  if (scale !== undefined && (wide !== undefined || tall !== undefined)) throw new ToolError('Give scale, or fit_wide and fit_tall, not both.')
  if (scale !== undefined) patch.scale = scale
  if (wide !== undefined || tall !== undefined) {
    const fit: [number, number] = [wide ?? now.fit?.[0] ?? 0, tall ?? now.fit?.[1] ?? 0]
    if (fit.some((n) => n < 0)) throw new ToolError('fit_wide and fit_tall are 0 or more.')
    patch.fit = fit
  }
  const margins = args.margins as Record<string, unknown> | undefined
  if (margins && typeof margins === 'object') {
    for (const [side, v] of Object.entries(margins)) {
      if (!['left', 'right', 'top', 'bottom', 'header', 'footer'].includes(side) || typeof v !== 'number') throw new ToolError('margins has left, right, top, bottom, header or footer, each in inches.')
      patch.margins = { ...patch.margins, [side]: v }
    }
  }
  for (const [arg, key] of [['print_area', 'area'], ['repeat_rows', 'titleRows'], ['repeat_columns', 'titleCols']] as const) {
    const v = str(args, arg)
    if (v !== undefined) patch[key] = v
  }
  const breaks = (key: 'row_breaks' | 'column_breaks', was: number[], one: (v: unknown) => number): [number, boolean][] | undefined => {
    const list = args[key]
    if (list === undefined) return undefined
    if (!Array.isArray(list)) throw new ToolError(`${key} is a list, like ${key === 'row_breaks' ? '[21, 41]' : '["F"]'}.`)
    const at = list.map(one)
    if (at.some((n) => !(n > 0))) throw new ToolError('The first row and column already start a page.')
    return [...was.filter((n) => !at.includes(n)).map((n): [number, boolean] => [n, false]), ...at.map((n): [number, boolean] => [n, true])]
  }
  const rows = breaks('row_breaks', now.rowBreaks, (v) => Number(v) - 1)
  if (rows?.length) patch.rowBreaks = rows
  const cols = breaks('column_breaks', now.colBreaks, (v) => columnIndex(String(v)))
  if (cols?.length) patch.colBreaks = cols
  for (const [i, key] of (['header', 'footer'] as const).entries()) {
    const given = args[key] as Record<string, unknown> | undefined
    if (!given || typeof given !== 'object') continue
    const parts = sectionsOf(now.texts.usual[i])
    for (const [place, text] of Object.entries(given)) {
      const at = ['left', 'center', 'right'].indexOf(place)
      if (at < 0) throw new ToolError(`${key} has left, center or right.`)
      parts[at] = headerCodes(parts[at], text, normal)
      const picture = `${'LCR'[at]}${'HF'[i]}`
      if (now.texts.pictures[picture] && !sectionText(parts[at]).includes('&[Picture]')) patch.pictures = { ...patch.pictures, [picture]: null }
    }
    patch.texts = { ...patch.texts, [i ? 'oddFooter' : 'oddHeader']: joinSections(parts) }
  }
  for (const [arg, key] of [['gridlines', 'gridlines'], ['headings', 'headings'], ['center_horizontally', 'centerAcross'], ['center_vertically', 'centerDown'], ['black_and_white', 'blackAndWhite'], ['draft', 'draft'], ['show_page_ends', 'showBreaks']] as const) {
    const v = bool(args, arg)
    if (v !== undefined) patch[key] = v
  }
  const errors = str(args, 'errors')
  if (errors !== undefined) patch.errors = ERRORS[errors] ?? fail(`errors is ${Object.keys(ERRORS).join(', ')}.`)
  const comments = str(args, 'comments')
  if (comments !== undefined) patch.comments = COMMENTS[comments] ?? fail(`comments is ${Object.keys(COMMENTS).join(', ')}.`)
  return patch
}

/** A sheet's page setup in a few lines. */
function describePage(name: string, p: PageSetup): string {
  const paper = Object.entries(PAPERS).find(([, code]) => code === p.paperCode)?.[0]
  const pages = (n: number, way: string) => (n ? `${plural(n, 'page')} ${way}` : null)
  const out = [`${name} prints on ${paper ?? 'custom'} paper, ${p.landscape ? 'landscape' : 'portrait'}, ${p.fit ? `fitted to ${[pages(p.fit[0], 'across'), pages(p.fit[1], 'down')].filter(Boolean).join(' and ') || 'any number of pages'}` : `at ${p.scale}%`}.`]
  const inches = p.margins.map((pt) => Math.round((pt / 72) * 100) / 100)
  out.push(`Margins in inches: left ${inches[0]}, right ${inches[1]}, top ${inches[2]}, bottom ${inches[3]}, header ${inches[4]}, footer ${inches[5]}.`)
  if (p.area) out.push(`Print area: ${p.area}.`)
  if (p.titleRows) out.push(`Rows on every page: ${lineText(p.titleRows, true)}.`)
  if (p.titleCols) out.push(`Columns on every page: ${lineText(p.titleCols, false)}.`)
  if (p.rowBreaks.length) out.push(`Pages start at rows ${p.rowBreaks.map((r) => r + 1).join(', ')}.`)
  if (p.colBreaks.length) out.push(`Pages start at columns ${p.colBreaks.map(columnName).join(', ')}.`)
  for (const [i, name] of ['Header', 'Footer'].entries()) {
    const parts = sectionsOf(p.texts.usual[i]).map(sectionText)
    if (parts.some(Boolean)) out.push(`${name}: ${parts.map((t, k) => t && `${['left', 'center', 'right'][k]} “${t}”`).filter(Boolean).join(', ')}.`)
  }
  const on = [p.gridlines && 'gridlines', p.headings && 'headings', p.centered[0] && 'centered across', p.centered[1] && 'centered down', p.blackAndWhite && 'black and white', p.draft && 'no pictures or charts', p.comments === 'atEnd' && 'comments at the end', p.comments === 'onSheet' && 'the notes that always show', p.errors !== 'shown' && `errors as ${{ blank: 'blanks', dashes: '--', notAvailable: '#N/A' }[p.errors]}`].filter(Boolean)
  if (on.length) out.push(`With ${on.join(', ')}.`)
  if (!p.showBreaks) out.push('The sheet doesn’t show where pages end.')
  return out.join('\n')
}

const ALIGN: Record<string, string> = { left: 'left', center: 'center', right: 'right', general: '' }

export function sheetsTool(e: SheetsEngine, name: string, args: Args, author: string): Answer {
  // What the engine won't do in a PivotTable or on a protected sheet is an answer for the agent, not a dialog for whoever is at the screen.
  const told = e.onRefused
  e.onRefused = (why) => {
    if (why === PROTECTED) throw new ToolError(`That wasn’t changed. ${why}`)
    throw new ToolError('Those cells are part of a PivotTable, which works them out. Change it with edit_pivot_table.')
  }
  try {
    return runTool(e, name, args, author)
  } finally {
    e.onRefused = told
  }
}

function runTool(e: SheetsEngine, name: string, args: Args, author: string): Answer {
  if (name === 'edit_pivot_table') return editPivot(e, args)
  if (name === 'edit_slicer') return editSlicer(e, args)
  if (name === 'add_sheet' || name === 'edit_sheet' || name === 'delete_sheet') return editSheet(e, name, args)
  if (name === 'edit_name') return editName(e, args)
  const s = sheetIndex(e, str(args, 'sheet'))
  switch (name) {
    case 'edit_sparklines':
      return editSparks(e, args, s, rangeOf(need(str(args, 'range'), 'the range')))
    case 'comment_cell':
      return commentCell(e, s, args, author)
    case 'write_cells': {
      const clear = str(args, 'clear')
      const given = args.cells as Record<string, unknown> | undefined
      // Some clients send every property: an empty cells beside clear isn't both.
      const cells = given && typeof given === 'object' && !Object.keys(given).length && clear !== undefined ? undefined : given
      if (clear !== undefined) {
        if (cells !== undefined) throw new ToolError('Give cells or clear, not both.')
        const r = rangeOf(clear)
        e.run({ cmd: 'clear', sheet: s, range: r })
        selectRange(e, s, r)
        return { text: `Emptied ${refName(r.r0, r.c0)}${r.r1 > r.r0 || r.c1 > r.c0 ? `:${refName(r.r1, r.c1)}` : ''}.` }
      }
      if (!cells || typeof cells !== 'object' || Array.isArray(cells)) throw new ToolError('Give cells, like { "A1": "Total" }, or clear, like "A1:F40".')
      // Row by row, as a table takes in what's typed right under it.
      const entries = Object.entries(cells)
        .map(([ref, v]) => [cellRef(ref), String(v ?? '')] as const)
        .sort(([[r, c]], [[r2, c2]]) => r - r2 || c - c2)
      if (!entries.length) return { text: 'Nothing to write.' }
      if (bool(args, 'confirm') !== true) keepFormulas(e, s, entries)
      // Each cell is its own change (workbooks have no grouping), so undo takes back the last one.
      const tables = () => JSON.parse(e.doc.tables(s)) as TableView[]
      const before = new Map(tables().map((t) => [t.name, t.range]))
      for (const [[row, col], text] of entries) e.run({ cmd: 'input', sheet: s, row, col, text })
      const grown = tables().filter((t) => before.has(t.name) && before.get(t.name) !== t.range)
      const rows = entries.map(([[r]]) => r)
      const cols = entries.map(([[, c]]) => c)
      selectRange(e, s, { r0: Math.min(...rows), c0: Math.min(...cols), r1: Math.max(...rows), c1: Math.max(...cols) })
      return { text: [`Wrote ${plural(entries.length, 'cell')}.`, ...grown.map((t) => `The table ${t.name} is ${t.range} now.`)].join(' '), after: afterCells(e, s, entries.map(([rc]) => rc)) }
    }
    case 'format_cells': {
      const r = rangeOf(need(str(args, 'range'), 'the range'))
      if ((r.r1 - r.r0 + 1) * (r.c1 - r.c0 + 1) > 20_000) throw new ToolError('That range is too big to format at once. Format up to 20,000 cells at a time.')
      const patch: Record<string, unknown> = {}
      for (const [k, to] of [
        ['bold', 'bold'],
        ['italic', 'italic'],
        ['underline', 'underline'],
        ['strikethrough', 'strike'],
        ['wrap', 'wrap'],
        ['shrink', 'shrink'],
      ] as const) {
        const v = bool(args, k)
        if (v !== undefined) patch[to] = v
      }
      const font = str(args, 'font')
      if (font) patch.font = font
      const size = num(args, 'size')
      if (size !== undefined) {
        if (size < 1 || size > 409) throw new ToolError('Give a font size in points, from 1 to 409.')
        patch.size = size
      }
      for (const [k, to] of [['color', 'color'], ['border_color', 'borderColor']] as const) {
        const v = str(args, k)
        if (v !== undefined) patch[to] = ['', 'none'].includes(v.trim().toLowerCase()) ? '' : pickedColor(v, `The ${k}`, e.theme)
      }
      if (args.fill !== undefined && args.fill !== null) Object.assign(patch, fillPatch(cellFillOf(args.fill, e.theme)))
      const align = str(args, 'align')
      if (align !== undefined) {
        if (!(align in ALIGN)) throw new ToolError('align is left, center, right or general.')
        patch.align = ALIGN[align]
      }
      const valign = str(args, 'vertical_align')
      if (valign !== undefined) {
        if (!['top', 'center', 'bottom'].includes(valign)) throw new ToolError('vertical_align is top, center or bottom.')
        patch.valign = valign
      }
      const nf = str(args, 'number_format')
      if (nf !== undefined) {
        const out = formatCode(nf)
        if ('error' in out) throw new ToolError(out.error)
        patch.numberFormat = out.code
      }
      const borders = str(args, 'borders')
      if (borders !== undefined) {
        if (!['all', 'outside', 'bottom', 'diagonal_up', 'diagonal_down', 'none'].includes(borders)) throw new ToolError('borders is all, outside, bottom, diagonal_up, diagonal_down or none.')
        if (borders === 'diagonal_up') patch.diagonalUp = true
        else if (borders === 'diagonal_down') patch.diagonalDown = true
        else patch.borders = borders
      }
      const line = str(args, 'border_style')
      if (line !== undefined) {
        if (!BORDER_STYLES.includes(line)) throw new ToolError(`border_style is ${BORDER_STYLES.join(', ')}.`)
        patch.borderStyle = line
      }
      const merge = bool(args, 'merge')
      const like = str(args, 'like')
      const link = str(args, 'link')?.trim()
      if (!Object.keys(patch).length && merge === undefined && !like && link === undefined && args.superscript === undefined && args.subscript === undefined) throw new ToolError('Give what to change: like, bold, italic, underline, strikethrough, font, size, color, fill, align, vertical_align, wrap, shrink, number_format, borders, border_color, border_style, link or merge.')
      const address = link ? addressFor(link, e) : null
      if (link && !address) throw new ToolError('link is a web or email address, a file beside the workbook, or a place like #Sheet2!A1.')
      const part = str(args, 'part')
      const [sup, sub] = [bool(args, 'superscript'), bool(args, 'subscript')]
      if (part === undefined && (sup !== undefined || sub !== undefined)) throw new ToolError('superscript and subscript are for a part of a cell’s text. Give part.')
      if (part !== undefined) {
        if (sup !== undefined || sub !== undefined) patch.vert = sup ? 'super' : sub ? 'sub' : null
        const refused = like || link !== undefined || merge !== undefined ? 'part takes only what letters can have.' : e.formatPart(s, r, part, patch)
        if (refused) throw new ToolError(refused)
        selectRange(e, s, r)
        return { text: `Formatted “${part}” in ${refName(r.r0, r.c0)}.` }
      }
      const from = like ? rangeOf(like) : null
      // A block goes on whole, so one that doesn't fit would go past the range.
      if (from && ((r.r1 - r.r0 + 1) % (from.r1 - from.r0 + 1) || (r.c1 - r.c0 + 1) % (from.c1 - from.c0 + 1))) throw new ToolError('range has to hold a whole number of the blocks in like. Give one cell in like for all of range, or a range as big as like.')
      let dropped = ''
      grouped(e, () => {
        if (from) {
          const look = e.run<string | null>({ cmd: 'copyFormat', sheet: s, range: from, exact: true })
          if (look) e.run({ cmd: 'paintFormat', sheet: s, range: r, look, exact: true })
        }
        // Before the rest, as it gives the text a look of its own.
        const refused = link === undefined ? null : e.setLink(address, s, r)
        if (refused) throw new ToolError(refused)
        if (Object.keys(patch).length) e.run({ cmd: 'format', sheet: s, range: r, patch })
        if (merge !== undefined) {
          // The engine's merge is a toggle: it unmerges what the range touches, or else merges it.
          let touches = false
          for (let row = r.r0; row <= r.r1 && !touches; row++) for (let c = r.c0; c <= r.c1 && !touches; c++) touches = cellOf(e, s, row, c).merged === true
          if (touches) e.run({ cmd: 'merge', sheet: s, range: r })
          if (merge && (r.r1 > r.r0 || r.c1 > r.c0)) {
            const drops = e.mergeDrops(s, r)
            const had = drops.slice(0, 40).map(([row, c, held]) => `${refName(row, c)}: ${held}`)
            if (had.length) dropped = ` Merging kept only ${refName(r.r0, r.c0)} and dropped what the other cells had: ${had.join(' | ')}${drops.length > 40 ? ` (and ${drops.length - 40} more)` : ''}`
            e.run({ cmd: 'merge', sheet: s, range: r })
          }
        }
      })
      selectRange(e, s, r)
      // A number format changes what cells show, so the answer shows them.
      const refs: [number, number][] = []
      if (nf !== undefined) for (let row = r.r0; row <= r.r1 && refs.length < 41; row++) for (let c = r.c0; c <= r.c1 && refs.length < 41; c++) if (cellOf(e, s, row, c).input) refs.push([row, c])
      return { text: `Formatted ${refName(r.r0, r.c0)}${r.r1 > r.r0 || r.c1 > r.c0 ? `:${refName(r.r1, r.c1)}` : ''}.${dropped}`, after: refs.length ? afterCells(e, s, refs) : undefined }
    }
    case 'resize_rows_columns': {
      const cols = str(args, 'columns')
      const rows = str(args, 'rows')
      if (!cols && !rows) throw new ToolError('Give columns (like "B:D") with width, or rows (like "3:10") with height, or hidden with either.')
      const hidden = bool(args, 'hidden')
      const hide = (rows: boolean, [from, to]: [number, number]) => {
        const out = e.run<{ error?: string } | null>({ cmd: 'hideLines', sheet: s, rows, from, to, hide: hidden })
        if (out?.error) throw new ToolError(out.error)
      }
      // Hiding needs no size.
      const sized = (k: string) => hidden === undefined || args[k] !== undefined
      const px = (k: string) => {
        const v = args[k]
        if (v === 'auto') return null
        const n = num(args, k)
        if (n === undefined) throw new ToolError(`Give ${k} in pixels, or "auto".`)
        if (n < 0 || n > 2000) throw new ToolError(`${k} is from 0 to 2000 pixels.`)
        return n
      }
      // All of it is read before any of it is done.
      const wide = cols ? { at: span(cols, false), size: sized('width') ? px('width') : undefined } : null
      const tall = rows ? { at: span(rows, true), size: sized('height') ? px('height') : undefined } : null
      if (hidden !== undefined) for (const [part, isRows] of [[wide, false], [tall, true]] as const) if (part) inSheet(e, s, part.at, isRows)
      grouped(e, () => {
        for (const [part, isRows] of [[wide, false], [tall, true]] as const) {
          if (!part) continue
          const { at: [from, to], size } = part
          if (size !== undefined) for (let i = from; i <= to; i++) e.run(isRows ? { cmd: 'rowHeight', sheet: s, row: i, px: size } : { cmd: 'columnWidth', sheet: s, col: i, px: size })
          if (hidden !== undefined) hide(isRows, part.at)
        }
      })
      return { text: `${hidden === undefined ? 'Set' : hidden ? 'Hid' : 'Showed'} ${[cols && `columns ${cols}`, rows && `rows ${rows}`].filter(Boolean).join(' and ')}.` }
    }
    case 'group_rows_columns': {
      const outline = str(args, 'outline')
      if (outline !== undefined && outline !== 'clear') throw new ToolError('outline is clear.')
      const totals = [[true, str(args, 'total_rows'), 'above'], [false, str(args, 'total_columns'), 'left']] as const
      if (outline || totals.some((t) => t[1])) {
        const tell = (cmd: Record<string, unknown> & { cmd: string }) => {
          const out = e.run<{ error?: string } | null>({ ...cmd, sheet: s })
          if (out?.error) throw new ToolError(out.error)
        }
        if (str(args, 'rows') || str(args, 'columns')) throw new ToolError('outline, total_rows and total_columns are for the whole sheet. Give them without rows or columns.')
        grouped(e, () => {
          for (const [rows, where, first] of totals) if (where) tell({ cmd: 'setSummary', rows, first: where === first })
          if (outline) tell({ cmd: 'clearOutline' })
        })
        const { rowGroups, colGroups } = e.geometryOf(s).info
        const now = [rowGroups && `rows: ${groupList(rowGroups, true)}`, colGroups && `columns: ${groupList(colGroups, false)}`].filter(Boolean)
        return { text: now.length ? `Groups now, ${now.join('; ')}.` : 'Nothing is grouped now.' }
      }
      const [rowText, colText] = [str(args, 'rows'), str(args, 'columns')]
      if ((rowText === undefined) === (colText === undefined)) throw new ToolError('Give rows (like "3:10") or columns (like "B:D"), not both.')
      const rows = rowText !== undefined
      const [from, to] = inSheet(e, s, span((rowText ?? colText)!, rows), rows)
      const [group, folded] = [bool(args, 'group'), bool(args, 'folded')]
      if (group === undefined && folded === undefined) throw new ToolError('Give group, folded or both.')
      const run = (cmd: Record<string, unknown> & { cmd: string }) => {
        const out = e.run<{ error?: string } | null>({ ...cmd, sheet: s, rows })
        if (out?.error) throw new ToolError(out.error)
      }
      if (group === false && folded !== undefined) throw new ToolError('Ungroup them first, then fold the group they’re still in.')
      grouped(e, () => {
        if (group !== undefined) run({ cmd: 'groupLines', from, to, group })
        if (folded === undefined) return
        const { info } = e.geometryOf(s)
        // The innermost one with all of them.
        const around = (rows ? info.rowGroups : info.colGroups)?.filter((g) => g.start <= from && g.end >= to) ?? []
        const inner = around.sort((a, b) => b.level - a.level)[0]
        if (!inner) throw new ToolError(`Those ${rows ? 'rows' : 'columns'} aren’t in a group.`)
        if (inner.folded !== folded) run({ cmd: 'foldGroup', level: inner.level, start: inner.start, fold: folded })
      })
      const { info } = e.geometryOf(s)
      const groups = (rows ? info.rowGroups : info.colGroups) ?? []
      return { text: groups.length ? `Groups of ${rows ? 'rows' : 'columns'} now: ${groupList(groups, rows)}.` : `No ${rows ? 'rows' : 'columns'} are grouped now.` }
    }
    case 'page_setup': {
      let printed = printedSetup(e, s)
      const patch = pagePatch(printed, args, e.normalFont().size)
      if (Object.keys(patch).length) {
        const why = changePage(e, s, patch, printed)
        if (why) throw new ToolError(why)
        printed = printedSetup(e, s)
      }
      return { text: describePage(e.sheets[s].name, printed) }
    }
    case 'insert_rows_columns': {
      const count = int(args, 'count') ?? 1
      if (count < 1 || count > 1000) throw new ToolError('count is from 1 to 1000.')
      const row = int(args, 'row')
      const col = str(args, 'column')
      if ((row === undefined) === (col === undefined)) throw new ToolError('Give row (a number) or column (a letter), not both.')
      if (row !== undefined) {
        if (row < 1) throw new ToolError('Rows count from 1.')
        e.run({ cmd: 'shiftRows', sheet: s, at: row - 1, n: count })
        return { text: `Inserted ${plural(count, 'row')} at row ${row}.` }
      }
      const c = columnIndex(col!)
      e.run({ cmd: 'shiftCols', sheet: s, at: c, n: count })
      return { text: `Inserted ${plural(count, 'column')} at column ${columnName(c)}.` }
    }
    case 'delete_rows_columns': {
      const rows = str(args, 'rows') ?? (int(args, 'rows') !== undefined ? String(int(args, 'rows')) : undefined)
      const cols = str(args, 'columns')
      if ((rows === undefined) === (cols === undefined)) throw new ToolError('Give rows (like "3:5") or columns (like "C:E"), not both.')
      if (rows !== undefined) {
        const [a, b] = span(rows, true)
        e.run({ cmd: 'shiftRows', sheet: s, at: a, n: -(b - a + 1) })
        return { text: `Deleted ${plural(b - a + 1, 'row')}.` }
      }
      const [a, b] = span(cols!, false)
      e.run({ cmd: 'shiftCols', sheet: s, at: a, n: -(b - a + 1) })
      return { text: `Deleted ${plural(b - a + 1, 'column')}.` }
    }
    case 'add_chart': {
      const r = rangeOf(need(str(args, 'range'), 'the range'))
      const kind = str(args, 'kind') ?? 'column'
      if (!CHART_KINDS.includes(kind)) throw new ToolError(`kind is ${listed(CHART_KINDS)}.`)
      const combine = kind === 'combo'
      if (e.run<number | null>({ cmd: 'addChart', sheet: s, range: r, kind: combine ? 'column' : kind, combine }) == null) throw new ToolError(`Those cells can’t make that chart. ${cannotBe(kind) ?? 'Give a range with numbers in it, labels in its first row or column.'}`)
      return { text: `Added chart ${e.chartsOf(s).length}, a ${kind} chart of ${refName(r.r0, r.c0)}:${refName(r.r1, r.c1)} on ${e.sheets[s].name}.` }
    }
    case 'edit_chart': {
      const i = need(int(args, 'chart'), 'the chart’s number')
      const c = chartAt(e, s, i)
      const kind = str(args, 'kind')
      if (kind !== undefined && !CHART_KINDS.includes(kind)) throw new ToolError(`kind is ${listed(CHART_KINDS)}.`)
      if (c.pivot && ['scatter', 'bubble', 'stock'].includes(kind ?? '')) throw new ToolError(`This chart plots a PivotTable, which a ${kind} chart can’t.`)
      const grouping = str(args, 'grouping')
      if (grouping !== undefined && !['standard', 'stacked', 'percent'].includes(grouping)) throw new ToolError('grouping is standard, stacked or percent.')
      const legend = str(args, 'legend')
      if (legend !== undefined && !['none', 'right', 'bottom', 'top', 'left'].includes(legend)) throw new ToolError('legend is none, right, bottom, top or left.')
      const patch: Record<string, unknown> = {}
      const title = str(args, 'title')
      if (title !== undefined) patch.title = title
      // A bar chart's value axis runs along the bottom, so its X axis is the value one.
      const [xk, yk] = (kind ?? c.kind) === 'bar' ? ['valTitle', 'catTitle'] : ['catTitle', 'valTitle']
      const xTitle = str(args, 'x_title')
      if (xTitle !== undefined) patch[xk] = xTitle
      const yTitle = str(args, 'y_title')
      if (yTitle !== undefined) patch[yk] = yTitle
      if (kind === 'combo') patch.combine = true
      else if (kind !== undefined) patch.kind = kind
      const second = str(args, 'second_title')
      if (second !== undefined) patch.secondTitle = second
      const look = str(args, 'look')
      if (look !== undefined && !CHART_LOOKS.includes(look)) throw new ToolError(`look is ${listed(CHART_LOOKS)}.`)
      if (look !== undefined) patch.variant = look
      const volume = bool(args, 'volume')
      if (volume !== undefined) patch.volume = volume
      if (args.series !== undefined) patch.series = seriesPatch(args.series, c)
      if (grouping !== undefined) patch.grouping = grouping === 'percent' ? 'percentStacked' : grouping
      if (legend !== undefined) patch.legend = legend
      const cells = str(args, 'range')
      if (cells !== undefined) patch.range = cells
      const colors = args.colors
      if (colors !== undefined) {
        if (!Array.isArray(colors)) throw new ToolError('colors is a list of colors, one per series, like ["#4472C4", "#ED7D31"].')
        patch.colors = colors.map((v, n) => {
          if (v === null || v === undefined) return null
          const t = String(v).trim()
          if (t === '' || ['auto', 'automatic', 'none', 'default'].includes(t.toLowerCase())) return ''
          return hexColor(t, `Series ${n + 1}’s color`).toUpperCase()
        })
      }
      const place = (['x', 'y', 'width', 'height'] as const).map((k) => num(args, k))
      if (place.some((v) => v !== undefined && v < 0)) throw new ToolError('x, y, width and height are 0 or more pixels.')
      const alt = altArg(args, c.alt)
      if (alt) patch.alt = alt
      const moving = place.some((v) => v !== undefined)
      if (!Object.keys(patch).length && !moving) throw new ToolError('Give what to change: title, x_title, y_title, second_title, kind, look, volume, grouping, legend, range, colors, series, x, y, width, height, alt_text or decorative.')
      if (Object.keys(patch).length && !e.run<boolean>({ cmd: 'setChart', sheet: s, index: i - 1, patch })) throw new ToolError(patch.series && kind === undefined ? 'That series can’t be drawn that way beside the others in its chart.' : `This chart’s cells can’t make that. ${cannotBe(kind ?? typeOf(c)) ?? ''}`.trim())
      if (moving) {
        const [x, y, w, h] = place
        e.run({ cmd: 'moveChart', sheet: s, index: i - 1, x: Math.round(x ?? c.x), y: Math.round(y ?? c.y), w: Math.round(Math.max(20, w ?? c.w)), h: Math.round(Math.max(20, h ?? c.h)) })
      }
      const now = e.chartsOf(s)[i - 1] ?? c
      return { text: `Changed ${describeChart(now, i)}.` }
    }
    case 'delete_chart': {
      const i = need(int(args, 'chart'), 'the chart’s number')
      chartAt(e, s, i)
      e.run({ cmd: 'deleteChart', sheet: s, index: i - 1 })
      const left = e.chartsOf(s).length
      return { text: `Deleted chart ${i}. ${e.sheets[s].name} has ${plural(left, 'chart')} now.` }
    }
    case 'edit_sheet_table': {
      const asked = need(str(args, 'table'), 'the table’s name')
      const all = () => e.sheets.flatMap((_, i) => JSON.parse(e.doc.tables(i)) as TableView[])
      const named = (name: string) => all().find((t) => t.name.toLowerCase() === name.toLowerCase())
      const table = named(asked)
      if (!table) throw new ToolError(all().length ? `There’s no table called “${asked}”, only ${all().map((t) => t.name).join(', ')}.` : 'This workbook has no tables.')
      const alt = altArg({ alt_text: args.alt_text }, table.alt)
      const name = str(args, 'name')?.trim()
      const patch: TablePatch = {}
      const style = str(args, 'style')
      if (style !== undefined) {
        const known = style === '' ? '' : e.tableStylesNow().find((s) => s.name.toLowerCase() === style.toLowerCase())?.name
        if (known === undefined) throw new ToolError(`There’s no table style “${style}”.`)
        patch.style = known
      }
      for (const [k, to] of [['header_row', 'header'], ['total_row', 'total'], ['banded_rows', 'rowBands'], ['banded_columns', 'columnBands'], ['first_column', 'firstColumn'], ['last_column', 'lastColumn']] as const) {
        const on = bool(args, k)
        if (on !== undefined) patch[to] = on
      }
      const restyled = Object.keys(patch).length > 0
      if (!alt && !name && !restyled) throw new ToolError('Give what to change: name, style, header_row, total_row, banded_rows, banded_columns, first_column, last_column or alt_text.')
      const on = e.sheets.findIndex((_, i) => (JSON.parse(e.doc.tables(i)) as TableView[]).some((t) => t.name === table.name))
      grouped(e, () => {
        const change = (called: string, trying = false) => {
          const why = restyled && e.changeTable(on, called, patch, trying)
          if (why) throw new ToolError(why.endsWith('.') ? why : `${why}.`)
        }
        // Before the rest, as nothing of what it's asked for stays when a part can't be done.
        change(table.name, true)
        for (const cmd of [name && { cmd: 'renameTable', name: table.name, to: name }, alt && { cmd: 'tableAltText', name: name || table.name, alt }]) {
          const out = cmd && e.run<{ error?: string } | null>(cmd)
          if (out && out.error) throw new ToolError(`${out.error}.`)
        }
        change(name || table.name)
      })
      return { text: `Changed the table: ${describeTable(named(name || table.name)!)}.` }
    }
  }
  throw new ToolError(`${name} isn’t for workbooks.`)
}

const describeName = (e: SheetsEngine, n: DefinedName) => `${n.name}${n.sheet === null ? '' : ` (only on ${e.sheets[n.sheet]?.name})`}: ${n.refers}`

function editName(e: SheetsEngine, args: Args): Answer {
  const name = need(str(args, 'name'), 'the name').trim()
  const on = str(args, 'sheet')
  const sheet = on === undefined ? null : sheetIndex(e, on)
  const was = e.definedNames().find((n) => n.sheet === sheet && n.name.toLowerCase() === name.toLowerCase()) ?? null
  const [refers, to] = [str(args, 'refers_to'), str(args, 'rename_to')]
  const gone = bool(args, 'delete') === true
  if (!was && (gone || to !== undefined || refers === undefined)) throw new ToolError(`There’s no name “${name}”. Give refers_to to make it.`)
  if (was && !gone && refers === undefined && to === undefined) throw new ToolError('Give refers_to, rename_to or delete.')
  const why = e.changeName(was, gone ? null : { name: to ?? was?.name ?? name, sheet, refers: refers ?? was!.refers })
  if (why) throw new ToolError(`${why}.`)
  return { text: 'Done.', after: () => `\nNames now: ${e.definedNames().map((n) => describeName(e, n)).join('; ') || 'none'}.` }
}

function editSheet(e: SheetsEngine, tool: string, args: Args): Answer {
  const name = str(args, 'name')?.trim()
  const list = () => `\nSheets now: ${e.sheets.map((x) => x.name).join(', ')}.`
  if (name !== undefined && (!name || name.length > 31 || /[\\/?*[\]:]/.test(name))) throw new ToolError('A sheet’s name is 1 to 31 characters, without \\ / ? * [ ] or :.')
  if (tool === 'add_sheet') {
    if (name && e.sheets.some((x) => x.name.toLowerCase() === name.toLowerCase())) throw new ToolError(`There’s a sheet “${name}” already.`)
    e.run({ cmd: 'addSheet' })
    if (name) e.run({ cmd: 'renameSheet', sheet: e.sheets.length - 1, name })
    return { text: 'Added.', after: list }
  }
  const s = sheetIndex(e, need(str(args, 'sheet'), 'the sheet'))
  if (tool === 'delete_sheet') {
    if (e.sheets.filter((x) => !x.hidden).length <= 1 && !e.sheets[s].hidden) throw new ToolError('That’s the only sheet showing; a workbook needs one.')
    e.run({ cmd: 'deleteSheet', sheet: s })
    return { text: 'Deleted.', after: list }
  }
  const to = int(args, 'to')
  const rtl = bool(args, 'right_to_left')
  if (!name && to === undefined && rtl === undefined) throw new ToolError('Give name, to or right_to_left.')
  if (to !== undefined && (to < 1 || to > e.sheets.length)) throw new ToolError(`to is from 1 to ${e.sheets.length}.`)
  if (name && e.sheets.some((x, i) => i !== s && x.name.toLowerCase() === name.toLowerCase())) throw new ToolError(`There’s a sheet “${name}” already.`)
  if (rtl !== undefined) e.run({ cmd: 'rightToLeft', sheet: s, on: rtl })
  if (name) e.run({ cmd: 'renameSheet', sheet: s, name })
  if (to !== undefined) e.run({ cmd: 'moveSheet', from: s, to: to - 1 })
  return { text: 'Done.', after: list }
}

/** replace_text in a workbook: in cell values on every sheet, whatever their case; formulas stay. */
export function replaceInSheets(e: SheetsEngine, find: string, by: string): string {
  if (!find) throw new ToolError('Give the text to find.')
  const found = e.run<{ sheet: number; row: number; col: number }[]>({ cmd: 'find', query: find })
  const isValue = (m: { sheet: number; row: number; col: number }) => { const cell = cellOf(e, m.sheet, m.row, m.col); return !cell.input.startsWith('=') && !cell.formulaHidden }
  const values = found.filter(isValue)
  if (!values.length) {
    e.run({ cmd: 'find', query: '' })
    return found.length ? `“${find}” is only in formulas, which replace_text leaves as they are. Use write_cells.` : `“${find}” isn’t in the workbook.`
  }
  const locked = values.filter((m) => e.isLocked(m.sheet, { r0: m.row, c0: m.col, r1: m.row, c1: m.col })).length
  const replaced = e.run<number>({ cmd: 'replaceAll', text: by })
  e.run({ cmd: 'find', query: '' })
  const left = found.length - values.length
  return `Replaced in ${plural(replaced, 'cell')}.${locked ? ` ${plural(locked, 'cell is', 'cells are')} locked on a protected sheet, and stayed.` : ''}${left ? ` ${plural(left, 'more match', 'more matches')} ${left === 1 ? 'is' : 'are'} in formulas, which replace_text leaves as they are.` : ''}`
}

/** The column and row headers' size in grid pixels, as the editor draws them (Grid.tsx). */
const HEAD_W = 46
const HEAD_H = 22

/** The biggest picture of a sheet, in pixels: one side, and all of it. */
const MAX_SIDE = 16000
const MAX_PIXELS = 40_000_000

/**
 * A sheet as the grid shows it: cells with their letters and numbers, pictures and charts. The
 * agent sees what people see — #### where a column is too narrow, say — and each chart is
 * outlined with its number, as edit_chart numbers them.
 */
export async function viewSheet(e: SheetsEngine, args: Args): Promise<Answer> {
  const s = sheetIndex(e, str(args, 'sheet'))
  const g = e.geometryOf(s)
  // Everything here is where it's drawn, which in a right-to-left sheet isn't from column A.
  const drawn = <T extends { x: number; w: number }>(b: T): T => ({ ...b, x: g.left(b.x, b.w) })
  const charts = e.chartsOf(s).map(drawn)
  const labels = args.labels !== false
  const want = Math.min(2400, Math.max(200, num(args, 'width') ?? 1400))
  const overlap = (v: { x: number; y: number; w: number; h: number }, b: { x: number; y: number; w: number; h: number }) => b.x + b.w > v.x && b.x < v.x + v.w && b.y + b.h > v.y && b.y < v.y + v.h

  // `chart` shows just that chart, closer up; `range` the cells given; the content otherwise.
  let cells: { r0: number; c0: number; r1: number; c1: number } | null = null
  let view: { x: number; y: number; w: number; h: number }
  const at = int(args, 'chart')
  if (at !== undefined) {
    const c = drawn(chartAt(e, s, at))
    const pad = 8
    view = { x: c.x - pad, y: c.y - pad, w: c.w + pad * 2, h: c.h + pad * 2 }
  } else {
    const wantRange = str(args, 'range')
    cells = wantRange
      ? rangeOf(wantRange)
      : { r0: 0, c0: 0, r1: Math.min(Math.max(g.info.content[0], 15), 120) - 1, c1: Math.min(Math.max(g.info.content[1], 8), 40) - 1 }
    view = { ...drawn({ x: g.x(cells.c0), w: g.x(cells.c1 + 1) - g.x(cells.c0) }), y: g.y(cells.r0), h: g.y(cells.r1 + 1) - g.y(cells.r0) }
    // A chart or picture overlapping the cells comes along; the view grows to take it whole.
    for (const b of [...charts, ...e.picturesOf(s).map(drawn)]) {
      if (!overlap(view, b)) continue
      const x0 = Math.min(view.x, b.x)
      const y0 = Math.min(view.y, b.y)
      view = { x: x0, y: y0, w: Math.max(view.x + view.w, b.x + b.w) - x0, h: Math.max(view.y + view.h, b.y + b.h) - y0 }
    }
  }

  const items: PaintItem[] = []
  /** The shapes over the charts. */
  const front: PaintItem[] = []
  if (cells) {
    // First, as it brings the code that styles a PivotTable's cells too.
    const pictures = await e.paintPictures(s, true)
    items.push(...await whileOpen(e, e.withFonts(() => {
      const painted = JSON.parse(e.doc.paint(s, cells.r0, cells.r1 + 1, cells.c0, cells.c1 + 1)) as { items: PaintItem[]; styles: PaintStyle[] }
      e.styles.add(painted.styles)
      return painted.items
    })))
    for (const { view: p, item } of pictures) if (overlap(view, drawn(p))) (p.front ? front : items).push(item)
  }

  // Column letters and row numbers sit in strips around the cells.
  const head = cells !== null
  const area = head ? { x: g.rtl ? view.x : view.x - HEAD_W, y: view.y - HEAD_H, w: view.w + HEAD_W, h: view.h + HEAD_H } : view
  // A tall range gets a smaller picture: a canvas can't be bigger than this.
  const scale = Math.min(want / area.w, 4, MAX_SIDE / area.h, Math.sqrt(MAX_PIXELS / (area.w * area.h)))
  const canvas = await draw({ width: g.width, height: g.height, items, styles: e.styles, media: e.media }, scale, [], area)
  const ctx = canvas.getContext('2d')!
  if (cells) {
    // The row numbers, beside column A.
    const rows = g.rtl ? view.x + view.w : area.x
    // Headers, as the editor draws them: a raised strip with the letter or number centered.
    ctx.fillStyle = '#f5f5f5'
    ctx.fillRect(rows, area.y, HEAD_W, HEAD_H)
    ctx.fillRect(view.x, area.y, view.w, HEAD_H)
    ctx.fillRect(rows, view.y, HEAD_W, view.h)
    ctx.fillStyle = '#d4d4d4'
    ctx.fillRect(g.rtl ? rows : view.x - 1, area.y, 1, area.h)
    ctx.fillRect(area.x, view.y - 1, area.w, 1)
    ctx.font = `11.5px ${getComputedStyle(document.body).fontFamily || 'sans-serif'}`
    ctx.fillStyle = '#6b6b6b'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    for (let c = cells.c0; c <= cells.c1; c++) {
      if (g.x(c + 1) <= g.x(c)) continue
      ctx.fillStyle = '#d4d4d4'
      if (c > cells.c0) ctx.fillRect(g.left(g.x(c), 0) - 0.5, area.y, 1, HEAD_H)
      ctx.fillStyle = '#6b6b6b'
      ctx.fillText(columnName(c), g.left((g.x(c) + g.x(c + 1)) / 2, 0), area.y + HEAD_H / 2 + 0.5)
    }
    for (let r = cells.r0; r <= cells.r1; r++) {
      if (g.y(r + 1) <= g.y(r)) continue
      ctx.fillStyle = '#d4d4d4'
      if (r > cells.r0) ctx.fillRect(rows, g.y(r) - 0.5, HEAD_W, 1)
      ctx.fillStyle = '#6b6b6b'
      ctx.fillText(String(r + 1), rows + HEAD_W / 2, (g.y(r) + g.y(r + 1)) / 2 + 0.5)
    }
  }
  // Charts aren't engine paint items; the editor draws them as SVG, so draw the same SVG here.
  const visibleCharts = charts.filter((c) => overlap(view, c))
  if (visibleCharts.length > 0) {
    const [{ renderToStaticMarkup }, { ChartSvg }] = await Promise.all([
      import('react-dom/server'),
      import('../../engine/sheets/Chart'),
    ])
    for (const c of visibleCharts) {
      const markup = renderToStaticMarkup(createElement(ChartSvg, { chart: c, width: c.w, height: c.h }))
      const svg = markup.slice(markup.indexOf('<svg'), markup.lastIndexOf('</svg>') + 6).replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"')
      const img = new Image()
      img.src = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }))
      try {
        await img.decode()
        ctx.drawImage(img, c.x, c.y, c.w, c.h)
      } catch {
        ctx.fillStyle = '#fff'
        ctx.fillRect(c.x, c.y, c.w, c.h)
        ctx.strokeStyle = '#d9d9d9'
        ctx.strokeRect(c.x, c.y, c.w, c.h)
      } finally {
        URL.revokeObjectURL(img.src)
      }
    }
  }
  if (front.length) await drawOver(ctx, { items: front, styles: e.styles, media: e.media })
  if (labels) for (const [i, c] of charts.entries()) if (overlap(view, c)) mark(ctx, { label: `chart ${i + 1}`, x: c.x, y: c.y, w: c.w, h: c.h }, 1 / scale)

  const { width: w, height: h } = canvas
  const picture = await canvasPicture(canvas)
  const shown = cells ? `${refName(cells.r0, cells.c0)}:${refName(cells.r1, cells.c1)}` : 'the cells under it'
  const text = [
    `Sheet “${e.sheets[s].name}”${at !== undefined ? `, chart ${at}` : `, ${shown}`}, ${w} × ${h}.${labels && charts.length ? ' Each chart is outlined in pink with its number.' : ''}`,
    ...e.chartsOf(s).map((c, i) => describeChart(c, i + 1)),
  ].join('\n')
  return { text, pictures: [picture] }
}

/** Where someone's selection is, from their presence. */
export function describeSheetsPlace(at: Record<string, unknown>): string {
  const [ar, ac] = at.a as [number, number]
  const [fr, fc] = at.f as [number, number]
  const a = refName(Math.min(ar, fr), Math.min(ac, fc))
  const b = refName(Math.max(ar, fr), Math.max(ac, fc))
  return `sheet ${at.sheet}, ${a === b ? a : `${a}:${b}`}`
}

export const HEADER_PLACES = ['header_left', 'header_center', 'header_right', 'footer_left', 'footer_center', 'footer_right']

/** A picture an agent gives, in a kind Excel opens. */
async function pictureFor(e: SheetsEngine, args: Args, local: boolean) {
  const got = await whileOpen(e, pictureBytes(args, local))
  const type = pictureType(got.bytes)
  if (!type) throw new ToolError('That isn’t a picture Writan can put in a workbook.')
  const pic = await whileOpen(e, scaledPicture(got.bytes, type, 1500, 1500))
  // Excel doesn't open the web's own kinds.
  return /png|jpeg|gif|bmp|tiff|emf|wmf/.test(pic.type) ? pic : whileOpen(e, toPngOrJpeg(pic.bytes, pic.type))
}

const cellIn = (text: string) => rangeOf(text)

/** add_sheet_shape and edit_sheet_shape. */
export const editShape = (e: SheetsEngine, name: string, args: Args, local: boolean) =>
  (name === 'add_sheet_shape' ? addSheetShape : editSheetShape)(e, args, sheetIndex(e, str(args, 'sheet')), cellIn, async (from) => {
    const pic = await pictureFor(e, from, local)
    return e.doc.addSheetPicture(pic.type, pic.bytes)
  })

/** add_picture in a workbook: on a sheet, or with `place` in the header or footer of its usual pages. */
export async function addPictureTo(e: SheetsEngine, args: Args, local: boolean): Promise<Answer> {
  const place = str(args, 'place')
  if (place === undefined) {
    const s = sheetIndex(e, str(args, 'sheet'))
    const pic = await pictureFor(e, args, local)
    return addSheetPicture(e, args, s, { media: e.doc.addSheetPicture(pic.type, pic.bytes), width: pic.width, height: pic.height }, cellIn)
  }
  const at = HEADER_PLACES.indexOf(place)
  if (at < 0) throw new ToolError(`place is ${HEADER_PLACES.join(', ')}.`)
  const pic = await pictureFor(e, args, local)
  const s = sheetIndex(e, str(args, 'sheet'))
  const [w, h] = [num(args, 'width'), num(args, 'height')]
  const scale = w === undefined && h === undefined ? Math.min(1, 240 / pic.width, 80 / pic.height) : undefined
  const width = w ?? (h !== undefined ? (h * pic.width) / pic.height : pic.width * scale!)
  const height = h ?? (w !== undefined ? (w * pic.height) / pic.width : pic.height * scale!)
  const [row, part] = [Math.floor(at / 3), at % 3]
  const { usual } = e.pageSetup(s).texts
  const sections = sectionsOf(usual[row])
  if (!sectionText(sections[part]).includes('&[Picture]')) sections[part] = `&G${sections[part]}`
  const media = e.doc.addHeaderPicture(pic.type, pic.bytes)
  const why = changePage(e, s, { texts: { [row ? 'oddFooter' : 'oddHeader']: joinSections(sections) }, pictures: { [`${'LCR'[part]}${'HF'[row]}`]: { media, width: width * 0.75, height: height * 0.75 } } })
  if (why) throw new ToolError(why)
  return { text: `Added the picture to the ${place.replace('_', ', ')} of “${e.sheets[s].name}”, ${Math.round(width)} × ${Math.round(height)} pixels.` }
}
