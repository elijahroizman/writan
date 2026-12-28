// What an agent can do in a Word document: read it by numbered paragraphs, see its pages, and
// do what people do in the editor: write, delete, style and format paragraphs and text, make
// lists and tables, and put in, resize and crop pictures. Edits answer with the paragraphs as
// they are once everyone has the change.

import type { AltText } from '../../engine/alt'
import type { LevelDraft, ListLook, ListStyle, TablePart, TablePartLook, TableStyleDraft, TableStyleInfo, Watermark, ParaFormat, ParaSide, StyleAnswer, StyleDraft, StyleLook, StyleOption, Restriction, WordEngine } from '../../engine/word/engine'
import { LINES } from '../../editors/docx/borderLines'
import { FORMATS as NUMBERS, PRESETS, sample } from '../../editors/docx/lists'
import { ID, idsOf } from './ids'
import { ALT, altArg, altNow, type Answer, type Args, bool, canvasPicture, clip, doc, found, foundAnswer, grouped, hexColor, HIGHLIGHTS, int, MARK, need, num, paraRef, pickedColor, plural, str, TEXT_FORMAT, type Tool, ToolError, whileOpen, wordsIn } from './common'
import type { PageSetup } from '../../engine/word/react'
import { changeDrawing, DRAWING_ARGS, drawingArgs, type Drawing, deleteDrawing, drawingAsked, drawingNow, INSERT_SHAPE, insertShape, themeOf, writeInShape } from './drawings'
import { draw } from './picture'
import { pictureBytes, pictureType, scaledPicture } from './pictures'
import { CONTROL_TOOL, controlTool } from './controls'
import { type Paragraphs, REFERENCE_TOOLS, referenceTool } from './references'

const TABLE_ACTIONS: Record<string, string> = {
  add_row_above: 'insertRowAbove',
  add_row_below: 'insertRowBelow',
  delete_row: 'deleteRow',
  add_column_left: 'insertColumnLeft',
  add_column_right: 'insertColumnRight',
  delete_column: 'deleteColumn',
  borders_all: 'bordersAll',
  borders_outside: 'bordersOutside',
  borders_none: 'bordersNone',
  fill: 'fill',
  delete_table: 'delete',
  same_column_widths: 'even',
  fit_columns_to_text: 'contents',
  fit_to_page: 'fit',
}
/** Those that change cells rather than rows and columns (`tableCells`). */
const CELL_ACTIONS = new Set(['even', 'contents', 'fit'])

const PAPER: Record<string, [number, number]> = { letter: [12240, 15840], a4: [11906, 16838], legal: [12240, 20160], a5: [8391, 11906] }
const MARGINS = ['top', 'bottom', 'left', 'right'] as const
/** Where a section can start, by an agent's names for it. */
const STARTS: Record<string, string> = { new_page: 'nextPage', same_page: 'continuous', even_page: 'evenPage', odd_page: 'oddPage' }

const NEW_PARAGRAPHS = {
  text: { type: 'string', description: 'One paragraph per line.' },
  paragraphs: {
    type: 'array',
    items: { type: 'object', properties: { text: { type: 'string' }, style: { type: 'string' } }, required: ['text'] },
    description: 'Instead of text, like [{"text": "Results", "style": "Heading 1"}].',
  },
}

/** What Word's text and paragraphs have that slides' don't, for format_text and edit_style. */
export const WORD_FORMAT = {
  small_caps: { type: 'boolean', description: 'Word.' },
  letter_spacing: { type: 'number', description: 'Word: points between letters, less than 0 to tighten.' },
  line_spacing: { type: 'number', description: 'Word: a multiple, like 1.15.' },
}

const SIDES = ['top', 'bottom', 'left', 'right', 'between'] as const
/** A table's borders and parts, by an agent's names for them. */
const TABLE_SIDES = ['top', 'bottom', 'left', 'right', 'between_rows', 'between_columns']
const TABLE_PARTS: Record<string, string> = {
  whole_table: 'wholeTable',
  header_row: 'firstRow',
  total_row: 'lastRow',
  first_column: 'firstCol',
  last_column: 'lastCol',
  odd_rows: 'band1Horz',
  even_rows: 'band2Horz',
  odd_columns: 'band1Vert',
  even_columns: 'band2Vert',
  top_left_cell: 'nwCell',
  top_right_cell: 'neCell',
  bottom_left_cell: 'swCell',
  bottom_right_cell: 'seCell',
}
/** Which parts of a table have the look its style gives them. */
const TABLE_FLAGS: Record<string, [TablePart, string]> = {
  header_row: ['firstRow', 'Whether the first row looks like a header.'],
  total_row: ['lastRow', 'Whether the last row looks like a total.'],
  first_column: ['firstColumn', 'Whether the first column stands out.'],
  last_column: ['lastColumn', 'Whether the last column stands out.'],
  banded_rows: ['bandedRows', 'Whether every other row is shaded.'],
  banded_columns: ['bandedColumns', 'Whether every other column is.'],
}
const TAB_KINDS = ['left', 'center', 'right', 'decimal']
const LEADERS = ['none', 'dot', 'hyphen', 'underscore']

export const WORD_TOOLS: Tool[] = [
  {
    name: 'insert_paragraphs',
    description:
      'Word: inserts paragraphs after paragraph `after`, or at the end with `at_end`. A paragraph without a style gets `style`, or what Word gives after the one before, like body text after a heading. Returns their numbers.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        after: paraRef('0 for the start'),
        at_end: { type: 'boolean', description: 'Instead of `after`.' },
        ...NEW_PARAGRAPHS,
        style: { type: 'string', description: 'Like "Heading 2".' },
      },
      required: ['document'],
    },
  },
  {
    name: 'replace_paragraphs',
    description:
      'Word: replaces paragraphs `from` to `to`. The first keeps the style of `from`. Paragraphs someone else wrote need `confirm`. A paragraph given by an id someone else has changed since is refused. Returns the new paragraphs.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        from: paraRef('The first'),
        to: paraRef('Default: `from`'),
        ...NEW_PARAGRAPHS,
        confirm: { type: 'boolean', description: 'Once they or your person agreed.' },
      },
      required: ['document', 'from'],
    },
  },
  {
    name: 'delete_paragraphs',
    description:
      'Word: deletes paragraphs `from` to `to`. Paragraphs someone else wrote need `confirm`. A paragraph given by an id someone else has changed since is refused.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        from: paraRef('The first'),
        to: paraRef('Default: `from`'),
        confirm: { type: 'boolean', description: 'Once they or your person agreed.' },
      },
      required: ['document', 'from'],
    },
  },
  {
    name: 'insert_table',
    description:
      'Word: inserts a table after paragraph `after`, or at the end with `at_end`. Its cells read as paragraphs “(in a table, row 1, column 2)”, which the paragraph tools edit.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        after: paraRef('0 for the start'),
        at_end: { type: 'boolean', description: 'Instead of `after`.' },
        rows: { type: 'integer', description: '1 to 200. Default: from `cells`, or 2.' },
        columns: { type: 'integer', description: '1 to 60. Default: from `cells`, or 2.' },
        cells: { type: 'array', items: { type: 'array', items: { type: 'string' } }, description: 'Rows of cell text, like [["Name", "Role"]].' },
      },
      required: ['document'],
    },
  },
  {
    name: 'edit_table',
    description:
      'Word: changes the table that paragraph `paragraph` is in: adds or deletes a row or column at its cell, merges cells, splits its cell, sets column widths, borders and fill, repeats the header row on each page, deletes the table, sets its alt text, or puts it in a style. With only `paragraph`, says its style and column widths.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('A paragraph in the cell'),
        action: { type: 'string', enum: Object.keys(TABLE_ACTIONS) },
        color: { type: 'string', description: 'For fill: like "#DDEBF7", or "none".' },
        merge_to: paraRef('Merges the cells from `paragraph`’s to this one’s, corner to corner'),
        split: {
          type: 'object',
          properties: { rows: { type: 'integer' }, columns: { type: 'integer' } },
          description: 'Splits the cell, like {"rows": 1, "columns": 2}. A merged one goes back to the cells it was with as many as it covers.',
        },
        column_widths: { type: 'array', items: { type: 'number' }, description: 'Every column’s width in inches, from the first.' },
        repeat_header: { type: 'boolean', description: 'Repeats the first row at the top of each page the table is on.' },
        alt_text: ALT.alt_text,
        style: { type: 'string', description: 'A table style: the document’s or one of Word’s, like "Grid Table 4 Accent 1", "List Table 3 Accent 2" or "Plain Table 1".' },
        ...Object.fromEntries(Object.entries(TABLE_FLAGS).map(([k, [, description]]) => [k, { type: 'boolean', description }])),
      },
      required: ['document', 'paragraph'],
    },
  },
  {
    name: 'edit_table_style',
    description:
      'Word: changes the table style `name`, and with it every table in it, or makes one from the table that `paragraph` is in and puts the table in it. Give only what changes. edit_table puts other tables in it.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        name: { type: 'string', description: 'Like "Price list" or "Grid Table 4 Accent 1".' },
        paragraph: paraRef('For a new one: a paragraph in the table it’s for'),
        parts: {
          type: 'array',
          items: {
            type: 'object',
            properties: {
              part: { type: 'string', enum: Object.keys(TABLE_PARTS) },
              fill: { type: 'string', description: 'Like "#1F3864", or "none".' },
              color: { type: 'string', description: 'Of the text, or "none" for its own.' },
              font: { type: 'string' },
              size: { type: 'number', description: 'In points.' },
              bold: { type: 'boolean' },
              italic: { type: 'boolean' },
              align: { type: 'string', enum: ['left', 'center', 'right', 'justify'] },
              borders: { type: 'array', items: { type: 'string', enum: TABLE_SIDES }, description: 'The sides with a line; [] for none.' },
              border_line: { type: 'string', enum: LINES.map((l) => l.value) },
              border_width: { type: 'number', description: 'In points, 0.25 to 12.' },
              border_color: { type: 'string' },
            },
            required: ['part'],
          },
        },
        new_name: { type: 'string', description: 'Not for Word’s own styles.' },
        delete: { type: 'boolean', description: 'Its tables go in the one it’s based on. Not for Word’s own styles.' },
      },
      required: ['document', 'name'],
    },
  },
  {
    name: 'insert_page_break',
    description: 'Word: starts paragraph `before` on a new page.',
    inputSchema: { type: 'object', properties: { document: doc, before: paraRef('The one to start the page with') }, required: ['document', 'before'] },
  },
  {
    name: 'edit_page_layout',
    description:
      'Word: changes paper, margins and columns, or starts a new section. For the whole document, or with only `from`, for the section paragraph `from` is in. With `from` and `to`, those paragraphs get a section of their own: on pages of their own for paper, orientation and margins, or on the same page for columns alone. Give only what changes, or nothing to read what it is.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        from: paraRef('The first one'),
        to: paraRef('The last one'),
        paper: { type: 'string', enum: Object.keys(PAPER) },
        orientation: { type: 'string', enum: ['portrait', 'landscape'] },
        margins: { type: 'object', properties: Object.fromEntries(MARGINS.map((k) => [k, { type: 'number' }])), description: 'In inches.' },
        columns: { type: 'integer', description: '1 to 45.' },
        column_space: { type: 'number', description: 'Between columns, in inches.' },
        column_widths: { type: 'array', items: { type: 'number' }, description: 'In inches, one for each column, for columns that aren’t alike.' },
        column_line: { type: 'boolean', description: 'A line between columns.' },
        section_break: { type: 'string', enum: Object.keys(STARTS), description: 'Starts a new section at paragraph `from`, or changes where its section starts.' },
        remove_section_break: { type: 'boolean', description: 'Joins the section of `from` to the one before it.' },
        column_break: { type: 'boolean', description: 'Starts a new column at `from`.' },
        first_page_header: { type: 'boolean', description: 'Whether the first page has a header and footer of its own.' },
        even_page_headers: { type: 'boolean', description: 'Whether even pages do, in the whole document.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'set_watermark',
    description: 'Word: puts words or a picture behind the text of every page, in place of the watermark there is. text: "" takes it out. With only `document`, says what it is.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        text: { type: 'string', description: 'Like "DRAFT".' },
        font: { type: 'string' },
        size: { type: 'number', description: 'In points. Default as big as fits.' },
        color: { type: 'string', description: 'Default "#C0C0C0".' },
        diagonal: { type: 'boolean', description: 'Default true.' },
        semitransparent: { type: 'boolean', description: 'Default true.' },
        path: { type: 'string', description: 'Of a picture, for agents on this computer.' },
        url: { type: 'string', description: 'The same.' },
        data: { type: 'string', description: 'A picture as base64.' },
        scale: { type: 'number', description: 'Of the picture, in percent. Default as wide as the text.' },
        washout: { type: 'boolean', description: 'Lightens the picture. Default true.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'set_header_footer',
    description:
      'Word: sets the text of the header or footer at the top or bottom of every page, making it if there is none, and says what it replaced. {page} in the text is the page’s number and {pages} how many there are, like "Page {page} of {pages}".',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        which: { type: 'string', enum: ['header', 'footer'] },
        text: { type: 'string', description: 'One paragraph per line. "" empties it.' },
        align: { type: 'string', enum: ['left', 'center', 'right'] },
        page: { type: 'integer', description: 'A page that has it, when the first page, even pages or a section have their own (edit_page_layout). Default 1.' },
      },
      required: ['document', 'which', 'text'],
    },
  },
  {
    name: 'format_paragraphs',
    description:
      'Word: borders, shading, tab stops and page breaks of paragraphs `from` to `to`. Give only what changes, or nothing to read what they have. The rest of their formatting is in format_text.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        from: paraRef('The first'),
        to: paraRef('Default: `from`'),
        borders: { type: 'array', items: { type: 'string', enum: SIDES }, description: 'The sides with a line; [] for none. “between” is between paragraphs with the same borders.' },
        border_line: { type: 'string', enum: LINES.map((l) => l.value) },
        border_width: { type: 'number', description: 'In points, 0.25 to 12.' },
        border_color: { type: 'string', description: 'Like "#2F5496".' },
        border_side: { type: 'string', enum: SIDES, description: 'The line, width, color and distance are for this side only. The others stay.' },
        border_distance: { type: 'integer', description: 'Points between the borders and the text, 0 to 31.' },
        shading: { type: 'string', description: 'The color behind them, like "#FFF2CC", or "none".' },
        tab_stops: {
          type: 'array',
          items: {
            type: 'object',
            properties: { inches: { type: 'number' }, align: { type: 'string', enum: TAB_KINDS }, leader: { type: 'string', enum: LEADERS } },
            required: ['inches'],
          },
          description: 'All of them, from the left margin, like [{"inches": 6.5, "align": "right", "leader": "dot"}]; [] for none.',
        },
        keep_with_next: { type: 'boolean', description: 'On the same page as the paragraph after.' },
        keep_lines_together: { type: 'boolean', description: 'All on one page.' },
        page_break_before: { type: 'boolean', description: 'Starts on a new page.' },
      },
      required: ['document', 'from'],
    },
  },
  {
    name: 'edit_list',
    description:
      'Word: changes how the list paragraph `from` is in numbers its levels, everywhere in the document, or puts paragraphs `from` to `to` in a new list numbered so. With only `from`, says how it is. For a plain list, use format_text.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        from: paraRef('The first'),
        to: paraRef('Default: `from`'),
        new: { type: 'boolean', description: 'A new list, though `from` is in one.' },
        levels: {
          type: 'array',
          items: {
            type: 'object',
            properties: {
              number: { type: 'string', enum: NUMBERS.map((f) => f.value) },
              text: { type: 'string', description: 'The label, with %1 for the first level’s number, or the bullet.' },
              start: { type: 'integer' },
              number_inches: { type: 'number', description: 'Where the number is, from the margin.' },
              text_inches: { type: 'number', description: 'Where the text starts.' },
              followed_by: { type: 'string', enum: ['tab', 'space', 'nothing'] },
              style: { type: 'string', description: 'Numbers every paragraph in this style, like "Heading 1", or "none".' },
              font: { type: 'string', description: 'Of the number; "" for the text’s.' },
              size: { type: 'number', description: 'In points; 0 for the text’s.' },
              bold: { type: 'boolean' },
              italic: { type: 'boolean' },
              color: { type: 'string', description: 'Like "#C00000", or "none" for the text’s.' },
              picture: { type: 'object', properties: { path: { type: 'string' }, url: { type: 'string' }, data: { type: 'string' } }, description: 'A picture as the bullet: a path or url (agents on this computer only), or data in base64.' },
            },
          },
          description: 'From the first; {} leaves one as it is. Like [{"number": "decimal", "text": "%1."}, {"number": "decimal", "text": "%1.%2."}].',
        },
        level: { type: 'integer', description: 'Puts the paragraphs at this level, 1 to 9.' },
        number: { type: 'integer', description: 'Starts the list again at `from` with this number.' },
        continue_previous: { type: 'boolean', description: 'Goes on from the list before instead of starting anew.' },
        style_name: { type: 'string', description: 'Makes the levels a list style called this, or puts the paragraphs in the one there is when no levels are given. "" for them not to be one.' },
      },
      required: ['document', 'from'],
    },
  },
  {
    name: 'edit_style',
    description:
      'Word: changes the style `name`, and with it everything in that style, or makes it if there is none. Give only what changes. format_text puts paragraphs or words in it.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        name: { type: 'string', description: 'Like "Heading 2" or "Callout".' },
        like: paraRef('Its look is this paragraph’s, which goes in it'),
        ...TEXT_FORMAT,
        ...WORD_FORMAT,
        space_before: { type: 'number', description: 'In points.' },
        space_after: { type: 'number', description: 'In points.' },
        based_on: { type: 'string', description: 'A style. Default for a new one: Normal.' },
        next: { type: 'string', description: 'The style of the paragraph Enter makes after it.' },
        for_text: { type: 'boolean', description: 'A new style is for words, not paragraphs.' },
        new_name: { type: 'string', description: 'Not for Word’s own styles.' },
        delete: { type: 'boolean', description: 'Its paragraphs become Normal. Not for Word’s own styles.' },
      },
      required: ['document', 'name'],
    },
  },
  {
    name: 'edit_picture',
    description:
      'Word: changes a picture, shape, text box or group in paragraph `paragraph`: its size and crop, how text goes around it, where it is, its fill, outline and effects, its text or its alt text. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('Its paragraph'),
        picture: { type: 'integer', description: 'Which picture or shape in the paragraph. Default 1.' },
        width: { type: 'number', description: 'In pixels, 96 to an inch. One alone keeps a picture’s proportions.' },
        height: { type: 'number', description: 'In pixels.' },
        left: { type: 'number', description: 'The share to crop, 0 to under 1.' },
        top: { type: 'number', description: 'The share to crop.' },
        right: { type: 'number', description: 'The share to crop.' },
        bottom: { type: 'number', description: 'The share to crop.' },
        reset: { type: 'boolean', description: 'Its own size, uncropped.' },
        like: paraRef('Copies the fill, line and effects of the drawing or picture in this paragraph'),
        like_picture: { type: 'integer', description: 'Which one in that paragraph. Default 1.' },
        ...DRAWING_ARGS,
        ...ALT,
      },
      required: ['document', 'paragraph'],
    },
  },
  INSERT_SHAPE,
  CONTROL_TOOL,
  ...REFERENCE_TOOLS,
]

const REFERENCE_NAMES = new Set(REFERENCE_TOOLS.map((t) => t.name))

// ── Reading

interface Para {
  path: number[]
  text: string
  /** Its style's name; none for Normal. */
  style?: string | null
  /** The style id Enter gives the paragraph after it, when that's another. */
  next?: string | null
  /** It starts a new page by its settings, rather than a break in its text. */
  startsPage?: boolean
}

const paragraphsOf = (e: WordEngine) =>
  (JSON.parse(e.doc.paragraphs()) as (Para & { marks?: number[] })[]).map(({ marks, ...p }): Para => {
    if (!marks) return p
    const text = p.text.split('')
    for (const i of marks) text[i] = MARK
    return { ...p, text: text.join('') }
  })

const samePath = (a: number[], b: number[]) => a.length === b.length && a.every((x, i) => x === b[i])
/** Whether two paragraphs are in the same list of blocks (the body, or one table cell). */
const sameList = (a: number[], b: number[]) => a.length === b.length && a.slice(0, -1).every((x, i) => x === b[i])
/** Whether paragraph `b` comes straight after `a` in the same list, with no other block between. */
const nextTo = (a: number[], b: number[]) => sameList(a, b) && b[b.length - 1] === a[a.length - 1] + 1

const shown = (t: string) => t.replaceAll(MARK, '').replace(/￼/g, '[picture]').replace(/\f/g, '[page break]')

/** A paragraph's text, with the alt text of what's in it. */
function described(e: WordEngine, p: Para): string {
  if (!p.text.includes('￼')) return shown(p.text)
  const alts = altTexts(e, p)
  let k = 0
  return shown(p.text.replace(/￼/g, () => alts[k++].map((alt) => (typeof alt === 'string' ? alt : altNow(alt ?? undefined) ? `[picture, ${altNow(alt!)}]` : '￼')).join('')))
}

/** The alt text of what's at each ￼ in a paragraph: one thing, or several drawings anchored together. Null for what can't have any, and what it says for text. */
const altTexts = (e: WordEngine, p: Para) => JSON.parse(e.doc.altTexts(Uint32Array.from(p.path))) as (AltText | string | null)[][]

/** The alt text of the table a paragraph is in, or null when it can't have any. */
const tableAlt = (e: WordEngine, p: Para) => JSON.parse(e.doc.tableAltText(Uint32Array.from(p.path))) as AltText | null

/** `[7 #k3f9x2]`, or `[7]` for an empty paragraph. */
const label = (n: number, id: string | null | undefined) => (id ? `[${n} ${id}]` : `[${n}]`)

function lines(e: WordEngine, from: number, to: number, history?: History): string[] {
  const paras = paragraphsOf(e)
  const ids = idsOf(paras.map((p) => p.text))
  const headings = JSON.parse(e.doc.outline()) as { text: string; depth: number; path: number[] }[]
  const inTable = (p: Para) => (p.path.length >= 4 ? p.path.slice(0, -3).join() : '')
  const tables = new Set(paras.slice(0, Math.max(0, from - 1)).map(inTable))
  const out: string[] = []
  for (let i = Math.max(1, from); i <= Math.min(paras.length, to); i++) {
    const p = paras[i - 1]
    // Its style, or for one that's a heading by its own outline level, which heading. The
    // outline counts levels from 0.
    const h = p.style ? null : headings.find((x) => samePath(x.path, p.path))
    const style = p.style ?? (h ? `Heading ${h.depth + 1}` : null)
    // A table cell's paragraph says which cell: (in a table, row 2, column 3).
    const cell = p.path.slice(-3)
    // A table's first paragraph says what the table's alt text is.
    const alt = inTable(p) && !tables.has(inTable(p)) ? altNow(tableAlt(e, p) ?? undefined) : ''
    tables.add(inTable(p))
    const where = p.path.length >= 4 ? ` (in a table, row ${cell[0] + 1}, column ${cell[1] + 1})${alt ? ` (the table’s ${alt})` : ''}` : p.path.length > 1 ? ' (in a table)' : ''
    const by = p.text.trim() ? history?.label(i) : null
    out.push(`${label(i, ids[i - 1])}${style ? ` (${style})` : ''}${where}${by ? ` {by ${by}}` : ''} ${p.startsPage ? '[page break]' : ''}${described(e, p)}`)
  }
  return out
}

/** What read_document's Word answer needs beside the document. */
export interface ReadContext {
  history?: History
  /** The relay's number of the last change this copy has. */
  version?: number
  /** Whether to explain how to read the answer: the first time only. */
  legend?: boolean
}

/** What a page's header or footer says, as set_header_footer takes it; null when it has none. */
function headerFooter(e: WordEngine, page: number, which: string): string | null {
  const text = e.doc.headerFooterText(page - 1, which)
  return text === undefined ? null : shown(text).trim()
}

/** Each header and footer in the document, once, with the pages it's on. */
function headersFooters(e: WordEngine): string[] {
  return ['Header', 'Footer'].flatMap((name) => {
    const pages = new Map<string, number[]>()
    for (let n = 1; n <= e.state.page.total; n++) {
      const text = headerFooter(e, n, name.toLowerCase())
      if (text) pages.set(text, [...(pages.get(text) ?? []), n])
    }
    return [...pages].map(([text, on]) => {
      // As runs, like 1, 3–5, 7.
      const runs: [number, number][] = []
      for (const n of on) {
        const run = runs[runs.length - 1]
        if (run?.[1] === n - 1) run[1] = n
        else runs.push([n, n])
      }
      const pagesOf = runs.map(([a, b]) => (a === b ? `${a}` : `${a}–${b}`)).join(', ')
      const where = on.length === e.state.page.total ? '' : ` on ${on.length === 1 ? 'page' : 'pages'} ${pagesOf}`
      return `${name}${where}: “${text}”`
    })
  })
}

export function readWord(e: WordEngine, args: Args, ctx: ReadContext = {}): string {
  const paras = paragraphsOf(e)
  const { history, version } = ctx
  const notes: string[] = []
  const at = (k: string) => paraNumber(paras, args, k, history, notes)
  const since = int(args, 'since')
  const v = version !== undefined ? `, version ${version}` : ''
  const legend = ctx.legend === false
    ? ''
    : ' Each line starts [number #id], and the tools take either. An id doesn’t change when others add or delete paragraphs. An empty paragraph, or one whose text another paragraph also has, has no id. (Heading 1) is the paragraph’s style; none means Normal. {by …} is who last changed its text; none means it was there before anyone joined. view_document shows a page as an image.'
  const head = `${plural(paras.length, 'paragraph')} on ${plural(e.state.page.total, 'page')}${v}.${legend}`
  if (since !== undefined) {
    if (!history) throw new ToolError('This document can’t say what changed since.')
    const changed = history.changedSince(since)
    const out = [`${plural(paras.length, 'paragraph')}${v}. Since version ${since}:`]
    for (const r of history.removedSince(since)) out.push(`- ${r.by ?? 'Someone'} deleted ${plural(r.count, 'paragraph')}.`)
    if (!changed.length && out.length === 1) return `Nothing changed since version ${since}${v ? `; this is${v.slice(1)}` : ''}.`
    if (changed.length) out.push(`${changed.length === 1 ? 'This paragraph is' : 'These paragraphs are'} new or changed (the rest are as they were):`)
    for (const n of changed) out.push(...lines(e, n, n, history))
    return [...notes, ...out].join('\n')
  }
  const from = Math.max(1, at('from') ?? 1)
  const to = Math.min(paras.length, at('to') ?? paras.length)
  const whole = from === 1 && to === paras.length
  const who = whole && history ? history.summary() : ''
  const around = whole ? headersFooters(e) : []
  return [...notes, head, ...around, ...(who ? [who] : []), ...lines(e, from, to, history)].join('\n')
}

/**
 * Paragraph number `args[k]`, given as a number or an id, or undefined if it isn't given. An id
 * that changed since is followed to what it is now, and `notes` says so; with `strict`, one that
 * someone else changed since is refused, so an edit doesn't write over what its agent hasn't read.
 */
function paraNumber(paras: Para[], args: Args, k: string, history: History | undefined, notes: string[], strict = false): number | undefined {
  const v = args[k]
  if (v === undefined || v === null || v === '') return undefined
  if (typeof v === 'number') return Math.trunc(v)
  if (typeof v !== 'string') throw new ToolError(`${k} is a paragraph’s number or id.`)
  const t = v.trim()
  if (/^\d+$/.test(t)) return Number(t)
  const m = ID.exec(t.toLowerCase())
  if (!m) throw new ToolError(`${k} is a paragraph’s number, or its id like "#k3f9x2"; “${t}” is neither.`)
  const id = `#${m[1]}`
  const ids = idsOf(paras.map((p) => p.text))
  const found = history ? history.find(ids, id) : ids.indexOf(id) >= 0 ? { n: ids.indexOf(id) + 1, by: [] } : null
  if (!found) throw new ToolError(`No paragraph ${id} now: it was deleted, its text is now another paragraph’s too (then it goes by its number), or it changed in a way Writan couldn’t follow. Read the document again (find_text finds a paragraph by its words).`)
  const now = ids[found.n - 1]
  if (now !== id) {
    const others = found.by.filter((c) => c !== 'you')
    const what = `${id} has changed since${others.length ? ` (${others.join(' and ')} changed it)` : ''}: it’s paragraph ${found.n}${now ? `, ${now},` : ''} now: “${clip(shown(paras[found.n - 1].text), 160)}”.`
    if (strict && others.length) throw new ToolError(`Not done: ${what} Read it, then call again with ${now ?? `paragraph ${found.n}`} if it’s still what you mean.`)
    notes.push(what)
  }
  return found.n
}

function para(paras: Para[], n: number | undefined, what = 'paragraph'): Para {
  if (n === undefined || n < 1 || n > paras.length) throw new ToolError(`There’s no ${what} ${n ?? ''}; the document has ${paras.length} paragraphs (1 to ${paras.length}).`)
  return paras[n - 1]
}

/** Selects from (path, offset) to (path, offset), offsets in UTF-16 units of the text. */
function select(e: WordEngine, a: [number[], number], f: [number[], number] = a) {
  e.run({ cmd: 'select', anchor: a, focus: f })
}

function styleOptions(e: WordEngine): StyleOption[] {
  return JSON.parse(e.doc.styleOptions()) as StyleOption[]
}

function styleNamed(e: WordEngine, name: string): StyleOption | undefined {
  const want = name.trim().toLowerCase().replace(/\s+/g, ' ')
  const options = styleOptions(e)
  // By id only when none has the name: a renamed style keeps the id it was made with.
  return options.find((o) => o.name.toLowerCase() === want) ?? options.find((o) => o.styleId.toLowerCase() === want.replace(/ /g, ''))
}

function styleOf(e: WordEngine, name: string): StyleOption {
  const hit = styleNamed(e, name)
  if (!hit) throw new ToolError(`No style “${name}”. Styles here: ${styleOptions(e).map((o) => o.name).join(', ')}.`)
  return hit
}

/** A style for paragraphs, by name. */
function styleId(e: WordEngine, name: string): string {
  const hit = styleOf(e, name)
  if (hit.character) throw new ToolError(`“${hit.name}” is a style for words. Put them in it with format_text and find.`)
  return hit.styleId
}

/** The answer after an edit: paragraphs `from` to `to` as they are now. */
const afterParas = (e: WordEngine, from: number, to: number, history?: History) => () => {
  const now = lines(e, from, to, history)
  return now.length ? `\nNow:\n${now.join('\n')}` : ''
}

/** A color an agent gave, which can be the theme's, as the engine takes it. */
const colorOf = (e: WordEngine, v: string, what: string) => pickedColor(v, what, themeOf(e)).slice(1)

/** How the selected text looks, from the editor's state. */
function looks(e: WordEngine): string {
  const s = e.state
  const bits = [
    s.style && `style ${s.style}`,
    s.font,
    // The editor's state gives sizes in half-points, as Word stores them.
    s.size ? `${s.size / 2}pt` : null,
    s.bold && 'bold',
    s.italic && 'italic',
    s.underline && 'underlined',
    s.strike && 'struck through',
    s.smallCaps && 'small caps',
    s.spacing ? `letters ${s.spacing / 20}pt apart` : null,
    s.color && `color ${s.color}`,
    s.highlight && `highlighted ${s.highlight}`,
    s.align && s.align !== 'left' ? `aligned ${s.align}` : null,
    s.list && `${s.list} list`,
    s.lineSpacing && s.lineSpacing !== 1 ? `line spacing ${s.lineSpacing}` : null,
  ]
  return bits.filter(Boolean).join(', ')
}

/**
 * Sets a toggle (bold…) for the whole selection. The state says on only when all of it is, so
 * a mixed selection reads as off: turning it off turns it all on first, then all off.
 */
function toggleTo(e: WordEngine, what: 'bold' | 'italic' | 'underline' | 'strike' | 'smallCaps', on: boolean) {
  if (!e.state[what]) e.run({ cmd: 'toggle', what })
  if (!on) e.run({ cmd: 'toggle', what })
}


/** Applies text and paragraph formatting to the selection; `toggles: false` leaves bold and the like. */
function applyFormat(e: WordEngine, args: Args, toggles = true) {
  const font = str(args, 'font')
  if (font) e.run({ cmd: 'font', family: font })
  const size = num(args, 'size')
  if (size !== undefined) e.run({ cmd: 'size', halfPoints: Math.round(size * 2) })
  for (const [k, what] of [
    ['bold', 'bold'],
    ['italic', 'italic'],
    ['underline', 'underline'],
    ['strikethrough', 'strike'],
    ['small_caps', 'smallCaps'],
  ] as const) {
    const v = bool(args, k)
    if (v !== undefined && toggles) toggleTo(e, what, v)
  }
  const color = str(args, 'color')
  if (color) e.run({ cmd: 'color', hex: colorOf(e, color, 'The color') })
  const highlight = str(args, 'highlight')
  if (highlight) e.run({ cmd: 'highlight', name: HIGHLIGHTS.find((h) => h.toLowerCase() === highlight.toLowerCase()) ?? 'yellow' })
  const letters = num(args, 'letter_spacing')
  if (letters !== undefined) e.run({ cmd: 'spacing', value: Math.round(letters * 20) })
  const align = str(args, 'align')
  if (align) e.run({ cmd: 'align', to: align })
  const list = str(args, 'list')
  if (list) {
    const want = list === 'none' ? null : list
    if (e.state.list !== want) e.run({ cmd: 'list', kind: want ?? 'none' })
  }
  const spacing = num(args, 'line_spacing')
  if (spacing !== undefined) e.run({ cmd: 'lineSpacing', value: spacing })
}

/** What format_text and edit_style check alike. */
function checkLook(args: Args) {
  const size = num(args, 'size')
  if (size !== undefined && (size < 1 || size > 1638)) throw new ToolError('Give a font size in points, from 1 to 1638.')
  const align = str(args, 'align')
  if (align && !['left', 'center', 'right', 'justify'].includes(align)) throw new ToolError('align is left, center, right or justify.')
}

function checkFormat(args: Args) {
  const slidesOnly = ['script', 'space_before', 'space_after', 'columns'].filter((k) => args[k] !== undefined)
  if (slidesOnly.length) throw new ToolError(`${slidesOnly.join(', ')} ${slidesOnly.length === 1 ? 'is' : 'are'} for presentations.`)
  const keys = ['like', 'style', 'font', 'size', 'bold', 'italic', 'underline', 'strikethrough', 'small_caps', 'letter_spacing', 'color', 'highlight', 'align', 'list', 'line_spacing']
  if (!keys.some((k) => args[k] !== undefined)) throw new ToolError(`Give what to change: ${keys.join(', ')}.`)
  checkLook(args)
  const list = str(args, 'list')
  if (list && !['bullet', 'numbered', 'none'].includes(list)) throw new ToolError('list is bullet, numbered or none.')
  const highlight = str(args, 'highlight')
  if (highlight && !HIGHLIGHTS.some((h) => h.toLowerCase() === highlight.toLowerCase())) throw new ToolError(`highlight is one of ${HIGHLIGHTS.join(', ')}.`)
}

/** Paragraph number `k` of a tool's arguments, given by number or id (see `paraNumber`), in `paras` if given. */
type At = (k: string, strict?: boolean, paras?: Para[]) => number | undefined

function formatWord(e: WordEngine, args: Args, at: At, history?: History): Answer {
  checkFormat(args)
  const paras = paragraphsOf(e)
  const fromN = need(at('from'), 'from (the first paragraph to format)')
  const toN = at('to') ?? fromN
  const from = para(paras, fromN)
  const to = para(paras, toN)
  if (toN < fromN) throw new ToolError('to comes before from.')
  const find = str(args, 'find')
  const styleName = str(args, 'style')
  const style = styleName ? styleOf(e, styleName) : null
  const likeN = at('like')
  const like = likeN === undefined ? null : para(paras, likeN)
  // Another paragraph's formatting goes on before the rest: with the paragraph's, or with `find` only the text's.
  let copied: string | null = null
  const copy = () => {
    if (!like) return
    select(e, [like.path, 0], [like.path, like.text.length])
    copied = e.copyFormat()
    if (copied && find) copied = JSON.stringify({ ...JSON.parse(copied), para: null })
  }
  const paint = () => void (copied && e.paintFormat(copied, false))
  // A style goes on whole paragraphs, before the formatting that goes over it. One for words goes on
  // the words found.
  const restyle = () => {
    if (!style || (find && style.character)) return
    select(e, [from.path, 0], [to.path, to.text.length])
    e.run({ cmd: 'style', id: style.styleId })
  }
  if (!find) {
    grouped(e, () => {
      copy()
      select(e, [from.path, 0], [to.path, to.text.length])
      paint()
      restyle()
      select(e, [from.path, 0], [to.path, to.text.length])
      applyFormat(e, args, false)
      // Bold and the like a paragraph at a time: turning one off across paragraphs of different
      // styles would follow only the first one's style.
      const toggles = ['bold', 'italic', 'underline', 'strikethrough', 'small_caps'].some((k) => args[k] !== undefined)
      for (let n = fromN; toggles && n <= toN; n++) {
        const p = paras[n - 1]
        select(e, [p.path, 0], [p.path, p.text.length])
        applyFormat(e, { bold: args.bold, italic: args.italic, underline: args.underline, strikethrough: args.strikethrough, small_caps: args.small_caps })
      }
      select(e, [from.path, 0], [to.path, to.text.length])
    })
    return { text: `Formatted ${fromN === toN ? `paragraph ${fromN}` : `paragraphs ${fromN}–${toN}`}: ${looks(e)}.`, after: afterParas(e, fromN, toN, history) }
  }
  // Only the text found, each time it's there: paragraph formatting (align, lists) goes to its paragraph.
  if (!paras.slice(fromN - 1, toN).some((p) => wordsIn(p.text, find).length)) throw new ToolError(`“${find}” isn’t in ${fromN === toN ? `paragraph ${fromN}` : `paragraphs ${fromN}–${toN}`}.`)
  let count = 0
  grouped(e, () => {
    copy()
    restyle()
    for (let n = fromN; n <= toN; n++) {
      const p = paras[n - 1]
      for (const [from, to] of wordsIn(p.text, find)) {
        select(e, [p.path, from], [p.path, to])
        paint()
        if (style?.character) e.run({ cmd: 'style', id: style.styleId })
        applyFormat(e, args)
        count++
      }
    }
  })
  return { text: `Formatted ${plural(count, 'match', 'matches')}: ${looks(e)}.`, after: afterParas(e, fromN, toN, history) }
}

const oneOf = (v: unknown, all: readonly string[], what: string) => {
  if (!all.includes(v as string)) throw new ToolError(`${what} is one of ${all.join(', ')}.`)
  return v as string
}

/** A list an agent gives, which some send as its text. */
function listOf(args: Args, k: string): unknown[] | undefined {
  let v = args[k]
  try {
    if (typeof v === 'string') v = JSON.parse(v)
  } catch {
    // Not a list, then.
  }
  if (v !== undefined && !Array.isArray(v)) throw new ToolError(`${k} is a list.`)
  return v as unknown[] | undefined
}

/** What the selected paragraphs have of what format_paragraphs sets. */
function paraLooks(f: ParaFormat): string {
  const mixed = f.tabsDiffer || [f.borders, f.shading, f.keepNext, f.keepLines, f.pageBreakBefore].includes(null)
  const bits = [
    ...(f.borders ?? []).map((b) => `${b.side === 'between' ? 'a line between them' : `${b.side} border`} ${b.line} ${b.size / 8}pt${b.color === 'auto' ? '' : ` ${b.color}`}${b.space === undefined ? '' : `, ${b.space}pt from the text`}`),
    f.shading && `shaded ${f.shading}`,
    f.tabs?.length && `tab stops at ${f.tabs.map((t) => `${+(t.at / 1440).toFixed(2)}in ${t.kind}${t.leader === 'none' ? '' : ` with ${t.leader} leader`}`).join(', ')}`,
    f.keepNext && 'kept with the next',
    f.keepLines && 'lines kept together',
    f.pageBreakBefore && 'on a new page',
    mixed && 'the rest differs between them',
  ]
  return bits.filter(Boolean).join('; ') || 'no borders, shading or tab stops'
}

/** Borders, shading, tab stops and what keeps paragraphs together. */
function formatParagraphs(e: WordEngine, paras: Para[], args: Args, at: At, history?: History): Answer {
  const from = need(at('from'), 'from (the first paragraph)')
  const to = at('to') ?? from
  const [first, last] = [para(paras, from), para(paras, to)]
  if (to < from) throw new ToolError('to comes before from.')
  const read = () => {
    select(e, [first.path, 0], [last.path, last.text.length])
    return JSON.parse(e.doc.paraFormat() ?? '{}') as ParaFormat
  }
  const now = read()

  const set: Partial<ParaFormat> = {}
  const sides = listOf(args, 'borders')?.map((s) => oneOf(s, SIDES, 'A border') as ParaSide['side'])
  const line = str(args, 'border_line')
  const width = num(args, 'border_width')
  const color = str(args, 'border_color')
  const space = int(args, 'border_distance')
  if (space !== undefined && (space < 0 || space > 31)) throw new ToolError('border_distance is 0 to 31 points.')
  if (width !== undefined && (width < 0.25 || width > 12)) throw new ToolError('border_width is 0.25 to 12 points.')
  const look = {
    ...(line === undefined ? {} : { line: oneOf(line, LINES.map((l) => l.value), 'border_line') }),
    ...(width === undefined ? {} : { size: Math.round(width * 8) }),
    ...(color === undefined ? {} : { color: colorOf(e, color, 'border_color') }),
    ...(space === undefined ? {} : { space }),
  }
  if (sides || Object.keys(look).length) {
    const there = now.borders ?? []
    if (!sides && !there.length && !args.border_side) throw new ToolError('Give borders too: the sides to put the line on.')
    const own = LINES.find((l) => l.value === line)?.size ?? 4
    // As the others are, but as far from the text as its own side is.
    const like = { line: there[0]?.line ?? 'single', size: Math.max(there[0]?.size ?? 4, own), color: there[0]?.color ?? 'auto' }
    const only = str(args, 'border_side') && oneOf(args.border_side, SIDES, 'border_side')
    const on = sides ?? there.map((b) => b.side)
    const one = (side: ParaSide['side']) => ({ ...like, ...there.find((b) => b.side === side), ...(only && side !== only ? {} : look), side })
    // Alone, a side leaves the others as they are, which may differ between the paragraphs.
    set.borders = only && !sides ? [one(only as ParaSide['side'])] : SIDES.map((side) => ({ ...one(side), ...(on.includes(side) ? {} : { line: 'none' }) }))
  }
  const shading = str(args, 'shading')
  if (shading !== undefined) set.shading = ['', 'none'].includes(shading.trim().toLowerCase()) ? '' : colorOf(e, shading, 'shading')
  const tabs = listOf(args, 'tab_stops')?.map((t) => {
    const stop = (t && typeof t === 'object' ? t : { inches: t }) as Args
    const inches = need(num(stop, 'inches'), 'each tab stop’s inches')
    if (Math.abs(inches) > 22) throw new ToolError('A tab stop is at most 22 inches from the margin.')
    return { at: Math.round(inches * 1440), kind: oneOf(stop.align ?? 'left', TAB_KINDS, 'A tab stop’s align'), leader: oneOf(stop.leader ?? 'none', LEADERS, 'A tab stop’s leader') }
  })
  set.keepNext = bool(args, 'keep_with_next')
  set.keepLines = bool(args, 'keep_lines_together')
  set.pageBreakBefore = bool(args, 'page_break_before')

  const which = from === to ? `Paragraph ${from}` : `Paragraphs ${from}–${to}`
  if (!tabs && Object.values(set).every((v) => v === undefined)) return { text: `${which}: ${paraLooks(now)}.` }
  grouped(e, () => {
    if (Object.values(set).some((v) => v !== undefined)) e.run({ cmd: 'paraFormat', set })
    // One at a time: together, each would keep the stops the others don't have.
    for (let n = from; tabs && n <= to; n++) {
      const p = paras[n - 1]
      select(e, [p.path, 0], [p.path, p.text.length])
      e.run({ cmd: 'paraFormat', set: { tabs } })
    }
  })
  return { text: `${which} now: ${paraLooks(read())}.`, after: afterParas(e, from, to, history) }
}

/** The pictures an agent gives for bullets, opened: one for each level that has any. No bigger than `size` pixels. */
type BulletPictures = ({ bytes: Uint8Array; type: string } | null)[]

async function bulletPictures(e: WordEngine, args: Args, local: boolean, size = 256): Promise<BulletPictures> {
  const given = (listOf(args, 'levels') ?? []).map((l) => (l as Args | null)?.picture as Args | undefined)
  const out = []
  for (const g of given) {
    if (!g || typeof g !== 'object') {
      out.push(null)
      continue
    }
    const { bytes } = await whileOpen(e, pictureBytes(g, local))
    const type = pictureType(bytes)
    if (!type) throw new ToolError('Give a picture like PNG or JPEG.')
    out.push(await whileOpen(e, scaledPicture(bytes, type, size, size)))
  }
  return out
}

/** How a list numbers its levels, and which level paragraphs are at. */
function editList(e: WordEngine, paras: Para[], args: Args, at: At, pictures: BulletPictures, history?: History): Answer {
  const from = need(at('from'), 'from (the first paragraph)')
  const to = at('to') ?? from
  const [first, last] = [para(paras, from), para(paras, to)]
  if (to < from) throw new ToolError('to comes before from.')
  const look = (p: Para) => {
    select(e, [p.path, 0])
    return JSON.parse(e.doc.listLook() ?? 'null') as ListLook | null
  }
  const inches = (l: Args, k: string) => {
    const v = num(l, k)
    if (v !== undefined && (v < 0 || v > 22)) throw new ToolError(`${k} is 0 to 22.`)
    return v === undefined ? undefined : Math.round(v * 1440)
  }
  const levels = listOf(args, 'levels')?.map((v): LevelDraft => {
    const l = (v && typeof v === 'object' ? v : {}) as Args
    const [number, style, start] = [str(l, 'number'), str(l, 'style'), int(l, 'start')]
    const [size, color] = [num(l, 'size'), str(l, 'color')]
    if (size !== undefined && (size < 0 || size > 1638)) throw new ToolError('size is up to 1638 points.')
    if (start !== undefined && (start < 0 || start > 32767)) throw new ToolError('start is 0 to 32767.')
    return {
      format: number === undefined ? undefined : oneOf(number, NUMBERS.map((f) => f.value), 'number'),
      text: str(l, 'text'),
      start,
      numberAt: inches(l, 'number_inches'),
      textAt: inches(l, 'text_inches'),
      after: l.followed_by === undefined ? undefined : oneOf(l.followed_by, ['tab', 'space', 'nothing'], 'followed_by'),
      style: style === undefined ? undefined : ['', 'none'].includes(style.toLowerCase()) ? '' : styleId(e, style),
      font: str(l, 'font'),
      size: size === undefined ? undefined : Math.round(size * 2),
      bold: bool(l, 'bold'),
      italic: bool(l, 'italic'),
      color: color === undefined ? undefined : ['', 'none'].includes(color.toLowerCase()) ? '' : colorOf(e, color, 'color'),
    }
  })
  if (levels && levels.length > 9) throw new ToolError('A list has 9 levels.')
  const level = int(args, 'level')
  if (level !== undefined && (level < 1 || level > 9)) throw new ToolError('level is 1 to 9.')
  const number = int(args, 'number')
  if (number !== undefined && (number < 0 || number > 32767)) throw new ToolError('number is 0 to 32767.')
  const goesOn = bool(args, 'continue_previous') === true
  const name = str(args, 'style_name')?.trim()
  const named = name ? (JSON.parse(e.doc.listStyles() ?? '[]') as ListStyle[]).find((s) => s.name.toLowerCase() === name.toLowerCase()) : undefined
  const refused = `A list style can’t be called “${name}”: another style has that name, or it has a comma, semicolon, brace or backslash in it.`
  const applies = !levels && !!named
  const makes = !!levels && (!look(first) || bool(args, 'new') === true)
  if (!levels && !applies && !look(first)) throw new ToolError(`Paragraph ${from} isn’t in a list. Give levels to put it in one.`)
  grouped(e, () => {
    if (levels) {
      select(e, [first.path, 0], [last.path, last.text.length])
      pictures.forEach((p, i) => {
        const id = p && e.doc.addBulletPicture(p.bytes, p.type)
        if (id) levels[i] = { ...levels[i], format: 'bullet', picture: id }
      })
      const given = (l: LevelDraft) => Object.fromEntries(Object.entries(l).filter(([, v]) => v !== undefined))
      // Another kind of number comes with its own label.
      const over = (l: LevelDraft, own: LevelDraft) => ({ ...l, ...(own.format ? { text: undefined } : {}), ...given(own) })
      const draft = { new: makes, ...(name === undefined ? {} : { name }), levels: makes ? PRESETS[0].levels.map((l, i) => over(l, levels[i] ?? {})) : levels }
      if (!e.run({ cmd: 'saveList', draft })) throw new ToolError(refused)
    }
    if (applies) {
      select(e, [first.path, 0], [last.path, last.text.length])
      e.run({ cmd: 'saveList', draft: { style: named!.id } })
    } else if (!levels && name !== undefined && !e.run({ cmd: 'saveList', draft: { name } })) throw new ToolError(refused)
    if (number !== undefined || goesOn) {
      select(e, [first.path, 0])
      if (!e.run({ cmd: 'restartList', ...(number === undefined ? {} : { at: number }) })) throw new ToolError(`There’s no list before paragraph ${from} to go on from.`)
    }
    for (let n = from; level !== undefined && n <= to; n++) {
      const now = look(paras[n - 1])
      const by = now ? level - 1 - now.level : 0
      for (let i = 0; i < Math.abs(by); i++) e.run({ cmd: 'indent', delta: Math.sign(by) })
    }
  })
  const now = look(first)
  const says = now ? `is number ${now.number} at level ${now.level + 1} of a list${now.style ? ` in the list style “${now.style[1]}”` : ''} whose levels start ${now.levels.map((_, i) => `“${sample(now.levels, i)}”`).join(', ')}` : 'isn’t in a list now'
  return { text: `Paragraph ${from} ${says}.`, after: levels || applies || goesOn || name !== undefined || number !== undefined || level !== undefined ? afterParas(e, from, to, history) : undefined }
}

const tableStyles = (e: WordEngine) => JSON.parse(e.doc.tableStyles() ?? '[]') as TableStyleInfo[]
const tableStyleNamed = (e: WordEngine, name: string) => {
  const want = name.trim().toLowerCase()
  return tableStyles(e).find((s) => s.name.toLowerCase() === want || s.id.toLowerCase() === want.replace(/ /g, ''))
}

/** Makes a table style, or changes or deletes one. */
function editTableStyle(e: WordEngine, paras: Para[], args: Args, at: At): Answer {
  const name = need(str(args, 'name')?.trim() || undefined, 'the style’s name')
  const known = tableStyleNamed(e, name)
  if (bool(args, 'delete')) {
    if (!known) throw new ToolError(`No table style “${name}”.`)
    if (!known.custom) throw new ToolError(`“${known.name}” is one of Word’s own styles, which stay.`)
    e.run({ cmd: 'saveTableStyle', draft: { id: known.id, delete: true } })
    return { text: `Deleted the table style “${known.name}”.` }
  }
  const newName = str(args, 'new_name')?.trim()
  if (newName && known && !known.custom) throw new ToolError(`“${known.name}” is one of Word’s own styles, which keep their names.`)
  const parts: NonNullable<TableStyleDraft['parts']> = {}
  for (const v of listOf(args, 'parts') ?? []) {
    const l = (v && typeof v === 'object' ? v : {}) as Args
    const part = TABLE_PARTS[oneOf(l.part, Object.keys(TABLE_PARTS), 'part')]
    const partColor = (k: string) => {
      const c = str(l, k)
      return c === undefined ? undefined : ['', 'none'].includes(c.toLowerCase()) ? '' : colorOf(e, c, k)
    }
    const [size, width, line] = [num(l, 'size'), num(l, 'border_width'), str(l, 'border_line')]
    if (size !== undefined && (size < 1 || size > 1638)) throw new ToolError('size is 1 to 1638 points.')
    if (width !== undefined && (width < 0.25 || width > 12)) throw new ToolError('border_width is 0.25 to 12 points.')
    const look: TablePartLook = {
      fill: partColor('fill'),
      color: partColor('color'),
      font: str(l, 'font'),
      size: size === undefined ? undefined : Math.round(size * 2),
      bold: bool(l, 'bold'),
      italic: bool(l, 'italic'),
      align: str(l, 'align') === undefined ? undefined : (oneOf(l.align, ['left', 'center', 'right', 'justify'], 'align') as TablePartLook['align']),
    }
    const wanted = listOf(l, 'borders')?.map((b) => oneOf(b, TABLE_SIDES, 'A border'))
    const there = (known?.parts[part]?.borders ?? []).filter((b) => b.line !== 'none')
    if (wanted || line !== undefined || width !== undefined || str(l, 'border_color') !== undefined) {
      if (line !== undefined) oneOf(line, LINES.map((x) => x.value), 'border_line')
      const as = (b?: { line: string; size: number; color: string }) => ({
        line: line ?? b?.line ?? 'single',
        size: width === undefined ? Math.max(b?.size ?? 4, LINES.find((x) => x.value === line)?.size ?? 0) : Math.round(width * 8),
        color: partColor('border_color') || b?.color || 'auto',
      })
      if (wanted) {
        const words: Record<string, string> = { between_rows: 'insideH', between_columns: 'insideV' }
        const on = wanted.map((b) => words[b] ?? b)
        look.borders = ['top', 'left', 'bottom', 'right', 'insideH', 'insideV'].map((side) => ({ ...as(there[0]), side, ...(on.includes(side) ? {} : { line: 'none' }) }))
      } else if (there.length) look.borders = there.map((b) => ({ side: b.side, ...as(b) }))
      else throw new ToolError('Give borders too: the sides to put the line on.')
    }
    parts[part] = { ...parts[part], ...look }
  }
  const draft: TableStyleDraft = { ...(known ? { id: known.id, ...(newName ? { name: newName } : {}) } : { name: newName ?? name }), parts }
  if (!known) {
    const p = para(paras, need(at('paragraph'), 'paragraph, one in the table the new style is for'))
    if (p.path.length < 4) throw new ToolError('That paragraph isn’t in a table.')
    select(e, [p.path, 0])
  }
  const done = e.run<StyleAnswer>({ cmd: 'saveTableStyle', draft })
  if (done.error !== undefined) throw new ToolError(`A table style can’t be called “${draft.name ?? name}”: another style has that name, or it has a comma, semicolon, brace or backslash in it.`)
  return { text: known ? `Changed the table style “${newName ?? known.name}”. Every table in it follows.` : `Made the table style “${draft.name}”, and the table is in it.` }
}

/** Makes a style, or changes or deletes one. */
function editStyle(e: WordEngine, args: Args, at: At): Answer {
  checkLook(args)
  const name = need(str(args, 'name')?.trim() || undefined, 'the style’s name')
  const known = styleNamed(e, name)
  if (bool(args, 'delete')) {
    const { name, styleId, custom } = styleOf(e, args.name as string)
    if (!custom) throw new ToolError(`“${name}” is one of Word’s own styles, which stay.`)
    e.run({ cmd: 'saveStyle', draft: { id: styleId, delete: true } })
    return { text: `Deleted the style “${name}”.` }
  }
  const newName = str(args, 'new_name')?.trim()
  if (newName && known && !known.custom) throw new ToolError(`“${known.name}” is one of Word’s own styles, which keep their names.`)
  const points = (k: string) => {
    const v = num(args, k)
    return v === undefined ? null : Math.round(v * 20)
  }
  const size = num(args, 'size')
  const color = str(args, 'color')
  const base = str(args, 'based_on')
  const next = str(args, 'next')
  const draft: StyleDraft = {
    ...(known ? { id: known.styleId } : { character: bool(args, 'for_text') ?? false }),
    ...(known ? (newName ? { name: newName } : {}) : { name: newName ?? name }),
    basedOn: base === undefined ? undefined : styleOf(e, base).styleId,
    next: next === undefined ? undefined : styleOf(e, next).styleId,
    look: {
      font: str(args, 'font'),
      size: size === undefined ? undefined : Math.round(size * 2),
      bold: bool(args, 'bold'),
      italic: bool(args, 'italic'),
      underline: bool(args, 'underline'),
      strike: bool(args, 'strikethrough'),
      smallCaps: bool(args, 'small_caps'),
      color: color ? colorOf(e, color, 'The color') : undefined,
      spacing: points('letter_spacing') ?? undefined,
      align: str(args, 'align') as StyleLook['align'],
      lineSpacing: num(args, 'line_spacing'),
      indents: { before: points('space_before'), after: points('space_after') },
    },
  }
  const like = at('like')
  let id = ''
  grouped(e, () => {
    if (like !== undefined) {
      const p = para(paragraphsOf(e), like)
      select(e, [p.path, 0], [p.path, p.text.length])
    }
    const done = e.run<StyleAnswer>({ cmd: 'saveStyle', draft: { ...draft, take: like === undefined ? 'nothing' : 'all' } })
    if (done.error === 'name') throw new ToolError(`A style can’t be called “${draft.name}”: another has that name, or it has a comma, semicolon, brace or backslash in it.`)
    if (done.error !== undefined) throw new ToolError('That style can’t be changed so. A style is based on another of its kind, for paragraphs or for words, that isn’t based on it.')
    id = done.id
  })
  const now = e.styleInfo({ id })!
  const l = now.look
  const bits = [
    l.font,
    l.size && `${l.size / 2}pt`,
    l.bold && 'bold',
    l.italic && 'italic',
    l.underline && 'underlined',
    l.strike && 'struck through',
    l.smallCaps && 'small caps',
    l.color && `color ${l.color}`,
    l.spacing ? `letters ${l.spacing / 20}pt apart` : null,
    l.align && l.align !== 'left' && `aligned ${l.align}`,
    l.lineSpacing && !now.character && `line spacing ${l.lineSpacing}`,
    l.indents.before !== null && `${l.indents.before / 20}pt before and ${(l.indents.after ?? 0) / 20}pt after`,
  ]
  return { text: `${known ? 'Changed' : 'Made'} the style “${now.name}”: ${bits.filter(Boolean).join(', ') || 'as the text around it'}.` }
}

/** How wide the columns of the table a paragraph is in are, in inches. */
const columnInches = (e: WordEngine, p: Para) => (JSON.parse(e.doc.tableColumns(Uint32Array.from(p.path))) as number[]).map((w) => Math.round((w / TWIPS_PER_INCH) * 100) / 100)

/** What edit_table's arguments change of a table's cells, in order: the `tableCells` command's `set`, and for a merge the cell it goes to. */
function cellChanges(e: WordEngine, paras: Para[], p: Para, args: Args, at: At): { set: object; to?: number[]; failed: string }[] {
  const out: { set: object; to?: number[]; failed: string }[] = []
  const widths = listOf(args, 'column_widths')
  if (widths) {
    const now = columnInches(e, p)
    if (widths.length !== now.length || !widths.every((w) => typeof w === 'number' && w > 0 && w <= 22)) throw new ToolError(`Give a width in inches for each of its ${now.length} columns, which are ${now.join(', ')} now.`)
    out.push({ set: { widths: (widths as number[]).map((w) => Math.round(w * TWIPS_PER_INCH)) }, failed: 'The columns couldn’t be made that wide.' })
  }
  const header = bool(args, 'repeat_header')
  if (header !== undefined) out.push({ set: { headerRows: header }, failed: 'The header row couldn’t be changed.' })
  const to = at('merge_to')
  const split = args.split as Args | undefined
  if (to !== undefined && split) throw new ToolError('Merge or split, one at a time.')
  if (to !== undefined) {
    const other = para(paras, to)
    if (other.path.length < 4 || other.path.slice(0, -3).join() !== p.path.slice(0, -3).join()) throw new ToolError(`Paragraph ${to} isn’t in the same table.`)
    out.push({ set: { merge: true }, to: other.path, failed: 'Those are one cell already. Give a paragraph in another cell for `merge_to`.' })
  }
  if (split) {
    const [rows, columns] = [int(split, 'rows') ?? 1, int(split, 'columns') ?? 1]
    if (rows < 1 || columns < 1 || rows * columns < 2) throw new ToolError('Split a cell into 2 or more, like {"rows": 1, "columns": 2}.')
    out.push({ set: { split: [rows, columns] }, failed: 'The cell couldn’t be split that way: a table has 63 columns at most.' })
  }
  return out
}

/** Fills a table's cells from a grid, from cell (r0, c0). `table` is the table's path. */
function fillTable(e: WordEngine, table: number[], cells: unknown[][], r0 = 0, c0 = 0) {
  cells.forEach((row, ri) =>
    row.forEach((v, ci) => {
      const cell = [...table, r0 + ri, c0 + ci]
      const inCell = paragraphsOf(e).filter((p) => p.path.length === cell.length + 1 && cell.every((x, i) => p.path[i] === x))
      if (!inCell.length) return
      const last = inCell[inCell.length - 1]
      select(e, [inCell[0].path, 0], [last.path, last.text.length])
      e.run({ cmd: 'paste', text: String(v ?? ''), json: null })
    }),
  )
}


/** Selects the nth picture or other object in a paragraph, as read_document lists them. Gives its alt text, if it can have any. */
function selectObject(e: WordEngine, n: number, which: number): AltText | undefined {
  const p = para(paragraphsOf(e), n)
  const alts = p.text.includes('￼') ? altTexts(e, p) : []
  let [at, nth] = [-1, which - 1]
  for (const here of alts) {
    at = p.text.indexOf('￼', at + 1)
    if (nth < here.length) {
      select(e, [p.path, at], [p.path, at + 1])
      e.doc.pickDrawing(nth)
      e.refresh()
      const alt = here[nth]
      return typeof alt === 'string' ? undefined : (alt ?? undefined)
    }
    nth -= here.length
  }
  throw new ToolError(which === 1 ? `Paragraph ${n} has no picture.` : `Paragraph ${n} has fewer than ${which} pictures.`)
}

/** The nth picture in a paragraph, selected, as the editor's state sees it. */
function selectPicture(e: WordEngine, n: number, which: number) {
  selectObject(e, n, which)
  const img = e.state.image
  if (!img) throw new ToolError(`That picture in paragraph ${n} can’t be changed here.`)
  return img
}

const EMU = 9525
const TWIPS_PER_INCH = 1440

/** Where insert_paragraphs and insert_table go: after paragraph `after`, or the last. */
function afterOf(args: Args, paras: Para[], at: At): number {
  const after = bool(args, 'at_end') === true || str(args, 'after')?.trim().toLowerCase() === 'end' ? paras.length : need(at('after'), 'after (a paragraph number or id, 0 for the start), or at_end')
  if (after < 0 || after > paras.length) throw new ToolError(`after is a paragraph number from 0 to ${paras.length}.`)
  return after
}

/** The paragraphs to write, from `paragraphs` or the lines of `text`, each with its style id if it names one (or `style` does). */
function newParagraphs(e: WordEngine, args: Args): { text: string; style: string | null }[] {
  const fallback = str(args, 'style')
  const list = args.paragraphs
  let out: { text: string; style?: string }[]
  if (Array.isArray(list) && list.length) {
    out = list.flatMap((p) => {
      const item = typeof p === 'string' ? { text: p } : p && typeof p === 'object' ? (p as Args) : {}
      const text = str(item, 'text')
      if (text === undefined) throw new ToolError('Each of paragraphs is like {"text": "…", "style": "Heading 1"}, with text.')
      const style = str(item, 'style') ?? fallback
      return text.replace(/\r\n?/g, '\n').split('\n').map((t) => ({ text: t, style }))
    })
  } else {
    out = need(str(args, 'text'), 'the text, or paragraphs')
      .replace(/\r\n?/g, '\n')
      .split('\n')
      .map((t) => ({ text: t, style: fallback }))
  }
  const ids = new Map<string, string>()
  return out.map((p) => {
    if (!p.style) return { text: p.text, style: null }
    if (!ids.has(p.style)) ids.set(p.style, styleId(e, p.style))
    return { text: p.text, style: ids.get(p.style)! }
  })
}

/** The style Enter gives after each paragraph style, by style id, from the whole style sheet. */
function nextStyles(e: WordEngine): Map<string, string> {
  return new Map(Object.entries(JSON.parse(e.doc.styleNexts()) as Record<string, string>))
}

/**
 * Resolves a batch line by line, as typing it would: its own style when given, else what Enter
 * after the line before gives. A style without a next keeps going, and one missing from the list
 * does too. `initial` is what Enter after the paragraph before the batch gives; with `keepFirst`,
 * the first line keeps the paragraph it replaces.
 */
function chainStyles(lines: { text: string; style: string | null }[], initial: string | null, nexts: Map<string, string>, keepFirst = false): (string | null)[] {
  let previous: string | null = null
  return lines.map((l, k) => {
    let style = l.style
    if (!style) {
      if (k === 0) style = keepFirst ? null : initial
      else if (previous) style = nexts.get(previous) ?? previous
      else style = initial
    }
    previous = style
    return style
  })
}

/** Sets the style of the paragraphs from number `first` on, each to its own: `styles[k]` for paragraph `first + k`, or leaves it where that's null. */
function styleEach(e: WordEngine, first: number, styles: (string | null)[]) {
  const now = paragraphsOf(e)
  styles.forEach((id, k) => {
    const p = now[first - 1 + k]
    if (!id || !p) return
    select(e, [p.path, 0], [p.path, p.text.length])
    e.run({ cmd: 'style', id })
  })
}

/**
 * For each of `b`, the index in `a` of the same paragraph if it was kept, else -1: the longest
 * common subsequence. Too long to compare (a big replace_text), nothing counts as kept.
 */
function keptFrom(a: string[], b: string[]): number[] {
  const out = b.map(() => -1)
  if (!a.length || !b.length || a.length * b.length > 4_000_000) return out
  const n = a.length
  const m = b.length
  // len[i][j]: the longest common run of a[i..] and b[j..].
  const len = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1))
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) len[i][j] = a[i] === b[j] ? len[i + 1][j + 1] + 1 : Math.max(len[i + 1][j], len[i][j + 1])
  for (let i = 0, j = 0; i < n && j < m; ) {
    if (a[i] === b[j]) {
      out[j] = i
      i++
      j++
    } else if (len[i + 1][j] >= len[i][j + 1]) i++
    else j++
  }
  return out
}

/** Who changed paragraphs in `History`, when it isn't known. */
type Client = string | null

/** Who wrote a paragraph that can't be told apart from the one next to it. */
const UNCLEAR = '?'

/**
 * Where a run of paragraphs `from` to `to` that was put in (or taken out of) `texts` could as well
 * have been, among neighbours with the same text: the first and last index it could cover.
 */
function slide(texts: string[], from: number, to: number): [number, number] {
  let s = from
  let e = to
  while (s > 0 && texts[s - 1] === texts[e]) {
    s--
    e--
  }
  const lo = s
  s = from
  e = to
  while (e + 1 < texts.length && texts[e + 1] === texts[s]) {
    s++
    e++
  }
  return [lo, e]
}

/**
 * What an agent's copy knows of each paragraph's past, from the changes it has seen: those made
 * before it joined too, which the relay's welcome brings. Who last changed its text (their client,
 * or null for what was there before anyone joined), the relay's number for that change, and what
 * each id became when its paragraph's text changed. The texts alone tell, by the paragraphs that
 * differ after each change, so it's a good guess, not a record.
 */
export class History {
  private texts: string[]
  private by: Client[]
  /** The relay's number of the change that last changed each paragraph's text; 0 for none. */
  private at: number[]
  /** Paragraphs deleted, with when and by whom. */
  private removed: { seq: number; client: Client; count: number }[] = []
  /** What an id became when its paragraph's text changed: the next id, and who changed it. */
  private next = new Map<string, { id: string; client: Client }>()
  /** Stops following the document. */
  stop: () => void = () => {}
  private readonly e: WordEngine
  /** This agent's copy, and its person's tab: what they wrote is the agent's and its person's. */
  private readonly me: string
  private readonly mine: string | null
  /** The name people here know a client by, here or gone. */
  private readonly nameOf: (client: string) => string | null
  constructor(e: WordEngine, me: string, mine: string | null, nameOf: (client: string) => string | null) {
    this.e = e
    this.me = me
    this.mine = mine
    this.nameOf = nameOf
    this.texts = snapshotWord(e)
    this.by = this.texts.map(() => null)
    this.at = this.texts.map(() => 0)
  }

  /** The document changed, in change number `seq`: what differs from before is `client`'s. */
  saw(client: Client, seq: number) {
    const a = this.texts
    const b = snapshotWord(this.e)
    let start = 0
    while (start < a.length && start < b.length && a[start] === b[start]) start++
    let endA = a.length - 1
    let endB = b.length - 1
    while (endA >= start && endB >= start && a[endA] === b[endB]) {
      endA--
      endB--
    }
    if (start > endA && start > endB) return
    // In between, a paragraph that's still there as it was keeps its writer (the longest run of
    // them in order); the rest are new or changed, and `client`'s.
    const oldMid = a.slice(start, endA + 1)
    const newMid = b.slice(start, endB + 1)
    const kept = keptFrom(oldMid, newMid)
    const by = newMid.map((_, j) => (kept[j] >= 0 ? this.by[start + kept[j]] : client))
    const at = newMid.map((_, j) => (kept[j] >= 0 ? this.at[start + kept[j]] : seq))
    // What each id became. Between two kept paragraphs, the changed ones pair up in order (typing
    // in one, Enter splitting it, replacing three with three); one more of the old ones than the
    // new went into the last of them (two joined into one).
    const oldIds = idsOf(a)
    const newIds = idsOf(b)
    const became = (i: number, j: number) => {
      const from = oldIds[i]
      const to = newIds[j]
      if (from && to && from !== to) this.alias(from, to, client)
    }
    // An id that stops being one paragraph's (its text is in another too now), or that a new
    // paragraph has again after its own changed away, can't be followed to from older ids: they'd
    // land on a paragraph they never meant.
    const live = new Set(newIds)
    const texts = new Set(b)
    const lost = new Set<string>()
    oldIds.forEach((id, i) => id && !live.has(id) && texts.has(a[i]) && lost.add(id))
    for (const id of live) if (id && this.next.delete(id)) lost.add(id)
    if (lost.size) for (const [from, to] of [...this.next]) if (lost.has(to.id)) this.next.delete(from)
    let i0 = 0
    let j0 = 0
    const gap = (i1: number, j1: number) => {
      for (let i = i0; i < i1; i++) if (j0 < j1) became(start + i, start + Math.min(j0 + (i - i0), j1 - 1))
    }
    kept.forEach((i, j) => {
      if (i < 0) return
      gap(i, j)
      i0 = i + 1
      j0 = j + 1
    })
    gap(oldMid.length, newMid.length)
    // An id whose paragraph went with nothing after it leads nowhere: older ids that led to it
    // mustn't reach a paragraph that has its text later.
    const ended = new Set(oldIds.filter((id): id is string => !!id && !live.has(id) && !this.next.has(id)))
    if (ended.size) for (const [from, to] of [...this.next]) if (ended.has(to.id)) this.next.delete(from)
    const gone = oldMid.length - kept.filter((i) => i >= 0).length - newMid.filter((_, j) => kept[j] < 0).length
    if (gone > 0) {
      this.removed.push({ seq, client, count: gone })
      if (this.removed.length > 1000) this.removed.splice(0, this.removed.length - 1000)
    }
    this.by = [...this.by.slice(0, start), ...by, ...this.by.slice(endA + 1)]
    this.at = [...this.at.slice(0, start), ...at, ...this.at.slice(endA + 1)]
    this.texts = b
    // An id a paragraph has now means that one: what an old paragraph with that text became is
    // forgotten.
    for (const id of newIds) if (id) this.next.delete(id)
    // Paragraphs put in or deleted next to ones with the same text could as well have been the
    // others: which of them is whose can't be told.
    const [lo, hi] = !oldMid.length ? slide(b, start, endB) : !newMid.length ? slide(a, start, endA) : [0, -1]
    const span = !oldMid.length ? newMid.length : oldMid.length
    if (hi - lo + 1 > span) {
      for (let i = lo; i <= (!oldMid.length ? hi : hi - span); i++) this.by[i] = UNCLEAR
    }
  }

  private alias(from: string, to: string, client: Client) {
    this.next.delete(from)
    this.next.set(from, { id: to, client })
    // The oldest go first: an id from long ago is unlikely to come up again.
    if (this.next.size > 50_000) this.next.delete(this.next.keys().next().value!)
  }

  /**
   * The paragraph an id is now, given every paragraph's id (`ids`): its number, and who changed its
   * text since the id was its ("you" for this agent). Null if none is.
   */
  find(ids: (string | null)[], id: string): { n: number; by: string[] } | null {
    const by = new Set<string>()
    const seen = new Set<string>()
    for (let at: string | undefined = id; at && !seen.has(at); ) {
      const n = ids.indexOf(at)
      if (n >= 0) return { n: n + 1, by: [...by] }
      seen.add(at)
      const step = this.next.get(at)
      if (step) by.add(step.client === this.me ? 'you' : this.who(step.client))
      at = step?.id
    }
    return null
  }

  private who(c: Client): string {
    if (!c) return 'someone'
    if (c === UNCLEAR) return 'unclear: one next to it has the same text'
    if (c === this.me) return 'you'
    const name = this.nameOf(c)
    if (c === this.mine) return name ? `${name}, your person` : 'your person'
    return name ?? 'someone who has left'
  }

  /** Who last changed paragraph `n`'s text, as read_document says it; null for nobody since it was shared. */
  label(n: number): string | null {
    const c = this.by[n - 1]
    return c ? this.who(c) : null
  }

  /** Who wrote how many paragraphs, for the top of a whole document's reading. */
  summary(): string {
    const count = new Map<string, number>()
    let before = 0
    this.by.forEach((c, i) => {
      if (!this.texts[i]?.trim()) return
      if (!c) before++
      else count.set(this.who(c), (count.get(this.who(c)) ?? 0) + 1)
    })
    if (!count.size) return ''
    const parts = [...count].map(([who, n]) => `${who} ${n}`)
    return `Who last changed each paragraph: ${parts.join(', ')}${before ? `; ${before} as they were before anyone joined` : ''}.`
  }

  /** The numbers of the paragraphs whose text changed after change number `seq`. */
  changedSince(seq: number): number[] {
    return this.at.flatMap((at, i) => (at > seq ? [i + 1] : []))
  }

  /** Paragraphs deleted after change number `seq`, by whom. */
  removedSince(seq: number): { by: string | null; count: number }[] {
    const out = new Map<string | null, number>()
    for (const r of this.removed) if (r.seq > seq) out.set(r.client ? this.who(r.client) : null, (out.get(r.client ? this.who(r.client) : null) ?? 0) + r.count)
    return [...out].map(([by, count]) => ({ by, count }))
  }

  /** Who wrote paragraph `n`, when it's someone else. An empty one has nothing to keep. */
  private other(n: number): string | null {
    const c = this.by[n - 1]
    return c && c !== this.me && c !== this.mine && this.texts[n - 1]?.trim() ? c : null
  }

  /** Whether this agent wrote paragraph `n`. */
  wrote(n: number): boolean {
    return this.by[n - 1] === this.me
  }

  /** Refuses to change paragraphs `from` to `to` without `confirm` when someone else wrote any of them. */
  check(from: number, to: number, args: Args, what: string) {
    if (bool(args, 'confirm') === true) return
    const who = new Set<string>()
    const which: number[] = []
    for (let n = from; n <= to; n++) {
      const c = this.other(n)
      if (c) {
        who.add(this.who(c))
        which.push(n)
      }
    }
    if (!which.length) return
    const list = which.length > 6 ? `${which.slice(0, 6).join(', ')}…` : which.join(', ')
    const unclear = which.filter((n) => this.by[n - 1] === UNCLEAR)
    const known = which.filter((n) => this.by[n - 1] !== UNCLEAR)
    const sameText = unclear.length ? ` ${unclear.length === 1 ? `Paragraph ${unclear[0]} has` : `Paragraphs ${unclear.slice(0, 6).join(', ')} have`} the same text as one next to it, so Writan can’t tell whose ${unclear.length === 1 ? 'it is' : 'each is'}.` : ''
    if (!known.length) throw new ToolError(`Not ${what}:${sameText} Check it’s what you mean, then call again with confirm: true.`)
    who.delete(this.who(UNCLEAR))
    const knownList = known.length > 6 ? `${known.slice(0, 6).join(', ')}…` : known.join(', ')
    if (unclear.length) throw new ToolError(
      `Not ${what}: ${known.length === 1 ? `paragraph ${knownList} is` : `paragraphs ${knownList} are`} ${[...who].join(' and ')}’s.${sameText} Ask your person first; once they agree, call again with confirm: true.`,
    )
    throw new ToolError(
      `Not ${what}: ${which.length === 1 ? `paragraph ${list} is` : `paragraphs ${list} are`} ${[...who].join(' and ')}’s. Ask your person first; once they agree, call again with confirm: true.`,
    )
  }
}

/** What edit_page_layout does. */
function pageLayout(e: WordEngine, paras: Para[], at: At, args: Args): Answer {
  const [from, to] = [at('from'), at('to')]
  const start = args.section_break === undefined ? undefined : STARTS[oneOf(args.section_break, Object.keys(STARTS), 'section_break')]
  const paper = args.paper === undefined ? undefined : PAPER[oneOf(args.paper, Object.keys(PAPER), 'paper')]
  const orientation = args.orientation === undefined ? undefined : oneOf(args.orientation, ['portrait', 'landscape'], 'orientation')
  const twips = (v: number) => Math.round(v * 1440)
  const margins = (args.margins && typeof args.margins === 'object' ? args.margins : {}) as Args
  const page: Record<string, number | boolean> = {}
  if (paper) [page.widthTwips, page.heightTwips] = paper
  if (orientation) page.landscape = orientation === 'landscape'
  for (const side of MARGINS) {
    const v = num(margins, side)
    if (v !== undefined && (v < 0 || v > 22)) throw new ToolError('A margin is 0 to 22 inches.')
    if (v !== undefined) page[side] = twips(v)
  }
  const widths = Array.isArray(args.column_widths) ? args.column_widths.map(Number) : undefined
  if (widths?.some((w) => !(w >= 0.1 && w <= 22))) throw new ToolError('A column is 0.1 to 22 inches wide.')
  const count = int(args, 'columns') ?? widths?.length
  if (count !== undefined && (count < 1 || count > 45)) throw new ToolError('columns is 1 to 45.')
  if (widths && widths.length !== count) throw new ToolError('Give a width for each column.')
  const [space, line] = [num(args, 'column_space'), bool(args, 'column_line')]
  const columns = count !== undefined || space !== undefined || line !== undefined
  const [first, even] = [bool(args, 'first_page_header'), bool(args, 'even_page_headers')]
  const [joins, breaks] = [bool(args, 'remove_section_break') === true, bool(args, 'column_break') === true]
  if (from === undefined && (to !== undefined || start || joins || breaks)) throw new ToolError('Give from, the paragraph it’s at.')
  if (to !== undefined && (start || joins || breaks)) throw new ToolError('section_break, remove_section_break and column_break are at one paragraph: give from without to.')
  const a = from === undefined ? undefined : para(paras, from)
  const b = to === undefined ? undefined : para(paras, to)
  if (from !== undefined && to !== undefined && to < from) throw new ToolError('to comes after from.')
  const setup = () => JSON.parse(e.doc.pageSetup()) as PageSetup
  const change = (draft: { change: string; [key: string]: unknown }, failed: string) => {
    if (!e.run({ cmd: 'layout', draft })) throw new ToolError(failed)
  }
  if (a) select(e, [a.path, 0], b ? [b.path, b.text.length] : undefined)
  const scope = b ? 'text' : a ? 'section' : 'all'
  grouped(e, () => {
    if (joins) change({ change: 'removeBreak' }, `Paragraph ${from} is in the first section, which has no break before it.`)
    if (start) {
      const place = JSON.parse(e.doc.selection()) as { anchor: [number[], number] }
      const now = setup()
      // Where a section starts already, only how it does changes. (The one before may be in a table.)
      const before = from! > 1 ? paras[from! - 2] : undefined
      if (before) select(e, [before.path, 0])
      const starts = !!before && setup().section < now.section
      e.run({ cmd: 'select', anchor: place.anchor, focus: place.anchor })
      change(starts ? { change: 'start', start } : { change: 'break', start }, `Paragraph ${from} is in a table, which is all in one section. Give the paragraph above it.`)
    }
    if (Object.keys(page).length) change({ change: 'page', to: scope, page }, 'That can’t be changed here.')
    if (columns) {
      const now = setup().columns
      const between = space === undefined ? now.spaceTwips : twips(space)
      const own = widths?.map((w, i) => [twips(w), i < widths.length - 1 ? between : 0])
      change({ change: 'columns', to: scope, count: count ?? now.count, space: between, ...(line === undefined ? {} : { line }), widths: own ?? (count === undefined && space === undefined ? now.widthsTwips : []) }, 'That can’t be changed here.')
    }
    if (first !== undefined) change({ change: 'firstPage', to: scope, on: first }, 'That can’t be changed here.')
    if (even !== undefined) change({ change: 'evenPages', on: even }, 'That can’t be changed here.')
    if (breaks) e.run({ cmd: 'columnBreak' })
  })
  const s = setup()
  const inch = (t: number) => String(Math.round((t / 1440) * 100) / 100)
  const starts = Object.entries(STARTS).find(([, v]) => v === s.start)?.[0].replace('_', ' ') ?? 'new column'
  const c = s.columns
  const says = [
    `${s.sections > 1 ? `Section ${s.section + 1} of ${s.sections}${s.section ? `, which starts on ${{ 'same page': 'the', 'even page': 'an', 'odd page': 'an' }[starts] ?? 'a'} ${starts},` : ''}` : 'The document'} is ${s.orientation}, ${inch(s.pageWidthTwips)} × ${inch(s.pageHeightTwips)} inches`,
    `with margins of ${MARGINS.map((k) => `${inch(s.marginsTwips[k])} (${k})`).join(', ')}`,
    c.count === 1 ? 'in one column' : `in ${c.count} columns${c.widthsTwips.length ? ` ${c.widthsTwips.map(([w]) => inch(w)).join(', ')} inches wide` : ` ${inch(c.spaceTwips)} inches apart`}${c.line ? ' with a line between them' : ''}`,
  ]
  const heads = [s.firstPage && 'its first page', s.evenPages && 'even pages'].filter(Boolean).join(' and ')
  return {
    text: `${says.join(', ')}.${heads ? ` There’s a header and footer of their own for ${heads}: set_header_footer sets them with page.` : ''}`,
    after: () => (start || joins || b ? `\n${plural(paragraphsOf(e).length, 'paragraph')} now. Read the document again for their numbers.` : ''),
  }
}

/** What a restricted document still takes, for agents. */
const RESTRICTED: Record<Restriction, string> = {
  readOnly: 'the document is only for reading, but for the parts it leaves open',
  comments: 'the document only takes comments, but for the parts it leaves open',
  trackedChanges: 'the document only takes tracked changes, which only a person can accept or reject once it’s lifted',
  forms: 'only its form can be filled in, with edit_form_control',
}

export async function wordTool(e: WordEngine, name: string, args: Args, local: boolean, history?: History): Promise<Answer> {
  if (name === 'edit_style' || name === 'format_paragraphs' || name === 'edit_list' || name === 'edit_table' || name === 'edit_table_style' || name === 'edit_page_layout' || name === 'set_watermark' || name === 'edit_picture' || name === 'insert_shape' || name === 'edit_form_control' || REFERENCE_NAMES.has(name)) await whileOpen(e, e.loadCommands())
  // Undoing a change to a header or a box leaves it open, and the tools work in the text.
  if (e.state.textBox) e.run({ cmd: 'leaveTextBox' })
  if (e.state.headerFooter) e.run({ cmd: 'exitHeaderFooter' })
  // Before the paragraphs are looked up: others may change the document while a picture comes.
  const pictures = name === 'edit_list' ? await bulletPictures(e, args, local) : name === 'set_watermark' ? await bulletPictures(e, { levels: [{ picture: args.path || args.url || args.data ? args : undefined }] }, local, 2400) : []
  const paras = paragraphsOf(e)
  // What an id that changed since is now, for the answer.
  const notes: string[] = []
  const at: At = (k, strict = false, now = paras) => paraNumber(now, args, k, history, notes, strict)
  const drawing = name === 'edit_picture' || name === 'insert_shape' ? await drawingArgs(e, args, local) : { looks: null }
  const refused = e.state.refused
  const answer = await wordEdit(e, paras, at, name, args, local, pictures, drawing, history)
  if (e.state.refused > refused) {
    const restricted = e.state.restriction && RESTRICTED[e.state.restriction.kind]
    throw new ToolError(restricted ? `That wasn’t changed: ${restricted}. Your person can lift that in the inspector, under Comments.` : 'Not all of that was changed: some of it is in a form control that’s locked, or that edit_form_control fills in. Read the document again.')
  }
  return notes.length ? { ...answer, text: `${[...new Set(notes)].join('\n')}\n${answer.text}` } : answer
}

async function wordEdit(e: WordEngine, paras: Para[], at: At, name: string, args: Args, local: boolean, pictures: BulletPictures, drawing: Drawing, history?: History): Promise<Answer> {
  if (REFERENCE_NAMES.has(name) || name === 'edit_form_control') {
    const paragraphs: Paragraphs = { now: () => paragraphsOf(e), at: (k) => at(k), pick: (n) => void selectObject(e, n, 1), after: (from, to) => afterParas(e, from, to, history) }
    return name === 'edit_form_control' ? controlTool(e, args, paragraphs) : referenceTool(e, name, args, paragraphs)
  }
  switch (name) {
    case 'insert_paragraphs': {
      const after = afterOf(args, paras, at)
      const lines = newParagraphs(e, args)
      const count = lines.length
      // They go in as paragraphs of their own, next to the one before without changing it, so
      // someone else adding paragraphs at the same place at the same moment keeps theirs too.
      // Without a style of their own, they're what Enter after the paragraph before gives: Normal
      // after a title. At the start there's none before, so it's what follows the first.
      // At the end, after everything in the body, even a table it ends with, like the last
      // paragraph that isn't in one.
      const atEnd = after === paras.length && after > 0 && (bool(args, 'at_end') === true || str(args, 'after')?.trim().toLowerCase() === 'end')
      const like = atEnd ? ([...paras].reverse().find((p) => p.path.length === 1) ?? para(paras, after)) : para(paras, Math.max(1, after))
      // The engine takes an index past the body's end as its end (there may be blocks after the
      // last paragraph that the list of paragraphs doesn't show).
      const where = atEnd
        ? [0xffffffff]
        : after === 0
          ? like.path
          : [...like.path.slice(0, -1), like.path[like.path.length - 1] + 1]
      const styles = chainStyles(lines, like.next ?? null, nextStyles(e))
      const result = e.run<string>({
        cmd: 'insertParagraphs',
        container: where.slice(0, -1),
        index: where[where.length - 1],
        like: like.path,
        paras: lines.map((l, k) => ({ text: l.text, style: styles[k] })),
      })
      if (result !== 'ok') throw new ToolError('That paragraph isn’t there any more. Read the document again.')
      // Someone else's may have gone in at the same place first: say where these are once the
      // relay has ordered them.
      const placed = (): number | null => {
        const texts = paragraphsOf(e).map((p) => p.text)
        const fits = (i: number) => lines.every((l, k) => texts[i + k] === l.text)
        // Nobody else added or removed paragraphs meanwhile: where they went.
        if (texts.length === paras.length + count && fits(after)) return after + 1
        // Someone did: the place with that text, if there's only one (that this agent wrote, when
        // there's more than one); else it can't tell which.
        const starts = texts.flatMap((_, i) => (fits(i) ? [i] : []))
        const mine = starts.filter((i) => history?.wrote(i + 1))
        const only = starts.length === 1 ? starts : mine
        return only.length === 1 ? only[0] + 1 : null
      }
      return {
        text: `Put in ${plural(count, 'paragraph')}.`,
        after: () => {
          const n = placed()
          if (n === null) return '\nSomeone else changed the document at the same time, and paragraphs with the same text are elsewhere too: read it again to see where these went.'
          return `\n${count > 1 ? `They’re paragraphs ${n}–${n + count - 1}` : `It’s paragraph ${n}`}.${afterParas(e, n, n + count - 1, history)()}`
        },
      }
    }
    case 'replace_paragraphs': {
      const fromN = need(at('from', true), 'from')
      const from = para(paras, fromN)
      const toN = at('to', true) ?? fromN
      const to = para(paras, toN)
      if (toN < fromN) throw new ToolError('to comes before from.')
      // Within one list of paragraphs, as for delete_paragraphs: a range into a table would
      // take the table with it.
      if (paras.slice(fromN - 1, toN).some((p) => !sameList(p.path, from.path))) {
        throw new ToolError('Those paragraphs aren’t all in one place (a table is in between, or some are in a table cell). Replace them in parts.')
      }
      for (let i = fromN; i < toN; i++) if (!nextTo(paras[i - 1].path, paras[i].path)) throw new ToolError('Something that isn’t a paragraph is among them. Replace the paragraphs around it separately.')
      const lines = newParagraphs(e, args)
      history?.check(fromN, toN, args, 'replaced')
      // The first keeps its paragraph's style; the rest are what Enter after it gives, as typing
      // them would make them: body text after a title, not more title.
      grouped(e, () => {
        select(e, [from.path, 0], [to.path, to.text.length])
        e.run({ cmd: 'paste', text: lines.map((l) => l.text).join('\n'), json: null })
        styleEach(e, fromN, chainStyles(lines, from.next ?? null, nextStyles(e), true))
      })
      return { text: 'Replaced.', after: afterParas(e, fromN, fromN + lines.length - 1, history) }
    }
    case 'delete_paragraphs': {
      const fromN = need(at('from', true), 'from')
      const toN = at('to', true) ?? fromN
      const from = para(paras, fromN)
      const to = para(paras, toN)
      // Only within one list of paragraphs (the body, or one table cell): a deletion that ran
      // into a table would take the table with it.
      if (toN < fromN || paras.slice(fromN - 1, toN).some((p) => !sameList(p.path, from.path))) {
        throw new ToolError('Those paragraphs aren’t all in one place (a table is in between, or some are in a table cell). Delete them in parts.')
      }
      // Nothing but paragraphs in between: a content control or other block the list skips
      // would go too.
      for (let i = fromN; i < toN; i++) if (!nextTo(paras[i - 1].path, paras[i].path)) throw new ToolError('Something that isn’t a paragraph is among them. Delete the paragraphs around it separately.')
      history?.check(fromN, toN, args, 'deleted')
      // The paragraphs go whole, as one change; the ones around them stay exactly as they were.
      const container = from.path.slice(0, -1)
      const result = e.run<string>({ cmd: 'deleteBlocks', container, from: from.path[from.path.length - 1], to: to.path[to.path.length - 1] })
      if (result === 'section') throw new ToolError('One of those paragraphs ends a section (it holds that section’s page setup), so it can’t be deleted. Delete the paragraphs around it.')
      if (result === 'missing') throw new ToolError('Those paragraphs aren’t there any more. Read the document again.')
      if (result === 'all') {
        // They're all there is in that list (a table cell, or the whole body): their text goes
        // and one empty paragraph stays.
        select(e, [from.path, 0], [to.path, to.text.length])
        e.run({ cmd: 'delete', word: false })
      }
      return { text: `Deleted ${plural(toN - fromN + 1, 'paragraph')}.`, after: afterParas(e, fromN - 1, fromN, history) }
    }
    case 'format_text':
      return formatWord(e, args, at, history)
    case 'format_paragraphs':
      return formatParagraphs(e, paras, args, at, history)
    case 'edit_list':
      return editList(e, paras, args, at, pictures, history)
    case 'edit_table_style':
      return editTableStyle(e, paras, args, at)
    case 'edit_style':
      return editStyle(e, args, at)
    case 'insert_table': {
      const after = afterOf(args, paras, at)
      const cells = Array.isArray(args.cells) ? (args.cells as unknown[]).map((r) => (Array.isArray(r) ? r : [r])) : null
      const rows = int(args, 'rows') ?? cells?.length ?? 2
      const cols = int(args, 'columns') ?? Math.max(1, ...(cells ?? [[0, 0]]).map((r) => r.length))
      if (rows < 1 || rows > 200 || cols < 1 || cols > 60) throw new ToolError('A table has 1 to 200 rows and 1 to 60 columns.')
      let first = 0
      grouped(e, () => {
        if (after === 0) select(e, [para(paras, 1).path, 0])
        else {
          const p = para(paras, after)
          select(e, [p.path, p.text.length])
          e.run({ cmd: 'enter' })
        }
        e.run({ cmd: 'insertTable', rows, cols })
        const now = paragraphsOf(e)
        first = now.findIndex((p, i) => i >= after && p.path.length > 1)
        if (first < 0) throw new ToolError('The table didn’t go in. Read the document again.')
        if (cells) fillTable(e, now[first].path.slice(0, -3), cells)
      })
      return { text: `Put in a ${rows} × ${cols} table.`, after: afterParas(e, first + 1, first + rows * cols, history) }
    }
    case 'edit_table': {
      const n = need(at('paragraph'), 'paragraph')
      const p = para(paras, n)
      if (p.path.length < 4) throw new ToolError(`Paragraph ${n} isn’t in a table.`)
      const alt = altArg({ alt_text: args.alt_text }, tableAlt(e, p) ?? undefined)
      const action = str(args, 'action')
      const op = action && TABLE_ACTIONS[action]
      if (action && !op) throw new ToolError(`action is one of ${Object.keys(TABLE_ACTIONS).join(', ')}.`)
      const color = str(args, 'color')
      if (op === 'fill' && !color) throw new ToolError('Give the fill color, like "#DDEBF7", or "none".')
      const wanted = str(args, 'style')
      const style = wanted === undefined ? undefined : tableStyleNamed(e, wanted)
      if (wanted !== undefined && !style)
        throw new ToolError(`No table style “${wanted}”. The document has: ${tableStyles(e).filter((s) => s.used).map((s) => s.name).join(', ')}. Word’s own are Table Grid Light, Plain Table 1 to 5, and Grid Table and List Table 1 Light, 2, 3, 4, 5 Dark, 6 Colorful and 7 Colorful, each also with Accent 1 to 6 after it.`)
      const flags = Object.entries(TABLE_FLAGS).flatMap(([k, [part]]) => (bool(args, k) === undefined ? [] : [[part, bool(args, k)!] as const]))
      const fill = op === 'fill' && color!.toLowerCase() !== 'none' ? colorOf(e, color!, 'The color') : null
      const changes = cellChanges(e, paras, p, args, at)
      select(e, [p.path, 0])
      grouped(e, () => {
        if (style) e.run({ cmd: 'tableLook', style: style.id })
        for (const [part, on] of flags) e.run({ cmd: 'tableLook', part, on })
        if (alt) e.run({ cmd: 'altText', alt })
        for (const { set, to, failed } of changes) {
          if (to) select(e, [p.path, 0], [to, 0])
          if (!e.run<boolean>({ cmd: 'tableCells', set })) throw new ToolError(failed)
        }
        if (op && CELL_ACTIONS.has(op)) e.run({ cmd: 'tableCells', set: { [op]: true } })
        else if (op) e.run({ cmd: 'table', op, color: fill })
      })
      if (!op && !changes.length) {
        const { styleName, look } = e.state.table!
        const on = Object.entries(TABLE_FLAGS).filter(([, [part]]) => look[part]).map(([k]) => k.replace('_', ' '))
        return { text: `${alt ? 'Done. ' : ''}The table is in the style “${styleName ?? 'none'}”, with a look for its ${on.join(', ') || 'cells alone'}. Its columns are ${columnInches(e, p).join(', ')} inches wide.` }
      }
      return { text: 'Done.', after: () => `\n${plural(paragraphsOf(e).length, 'paragraph')} now. Read the document again for their numbers.` }
    }
    case 'insert_page_break': {
      const n = need(at('before'), 'the paragraph to start a page with')
      const p = para(paras, n)
      if (p.path.length !== 1) throw new ToolError(`Paragraph ${n} is in a table. A page break goes before the table: give the paragraph above it, or put one there first.`)
      select(e, [p.path, 0])
      e.run({ cmd: 'pageBreak' })
      return { text: `It starts page ${e.state.page.current}, and is paragraph ${n + 1} now: the break is a paragraph of its own before it.`, after: afterParas(e, n, n + 1, history) }
    }
    case 'edit_page_layout':
      return pageLayout(e, paras, at, args)
    case 'set_watermark': {
      const [picture] = pictures
      const now = JSON.parse(e.doc.watermark() ?? 'null') as Watermark | null
      const said = (w: Watermark | null) => (!w ? 'There’s no watermark' : w.picture ? 'The watermark is a picture' : `The watermark says “${clip(w.text)}”`)
      const text = str(args, 'text')
      const [size, scale] = [num(args, 'size'), num(args, 'scale')]
      if (size !== undefined && (size < 1 || size > 1638)) throw new ToolError('size is 1 to 1638 points.')
      if (scale !== undefined && (scale < 1 || scale > 1000)) throw new ToolError('scale is 1 to 1000 percent.')
      if (!picture && text === undefined) {
        if (['font', 'size', 'color', 'diagonal', 'semitransparent', 'scale', 'washout'].some((k) => args[k] !== undefined)) throw new ToolError('Give the watermark’s text or picture too.')
        return { text: `${said(now)}.` }
      }
      const color = str(args, 'color')
      const part = picture && e.doc.addWatermarkPicture(picture.bytes, picture.type)
      const mark = picture
        ? { picture: part, scale: scale ?? null, washout: bool(args, 'washout') ?? true }
        : { text, font: str(args, 'font') ?? 'Calibri', size: size ?? null, color: color === undefined ? 'C0C0C0' : hexColor(color, 'color').toUpperCase(), diagonal: bool(args, 'diagonal') ?? true, faded: bool(args, 'semitransparent') ?? true }
      if (picture && !part) throw new ToolError('That isn’t a picture Writan can put in a document.')
      if (!e.run({ cmd: 'layout', draft: { change: 'watermark', mark: picture || text?.trim() ? mark : null } })) throw new ToolError('This document can’t have a watermark.')
      return { text: picture || text?.trim() ? 'Done. view_document shows it.' : now ? 'Took the watermark out.' : 'There’s no watermark to take out.' }
    }
    case 'set_header_footer': {
      const which = need(str(args, 'which'), 'which: header or footer')
      if (which !== 'header' && which !== 'footer') throw new ToolError('which is header or footer.')
      const text = str(args, 'text')
      if (text === undefined) throw new ToolError(`Give the ${which}’s text, or "" to empty it.`)
      const align = str(args, 'align')
      if (align !== undefined && !['left', 'center', 'right'].includes(align)) throw new ToolError('align is left, center or right.')
      const total = e.state.page.total
      const asked = int(args, 'page')
      const page = asked ?? 1
      if (page < 1 || page > total) throw new ToolError(`There’s no page ${page}; the document has ${plural(total, 'page')}.`)
      const was = headerFooter(e, page, which)
      if (!text && was === null) return { text: `There’s no ${which} to empty.` }
      // A page without one where others have one is a cover, which may not be the one that's meant.
      const other = was === null && asked === undefined ? Array.from({ length: total }, (_, i) => i + 1).find((n) => headerFooter(e, n, which) !== null) : undefined
      if (other) throw new ToolError(`Page ${page} has no ${which} of its own, and page ${other} does. Give page: ${other} to change that one, or page: ${page} to give this page its own.`)
      try {
        if (e.run({ cmd: 'editHeaderFooter', page: page - 1, which }) !== true) throw new ToolError(`This document can’t have a ${which}.`)
        grouped(e, () => {
          e.run({ cmd: 'selectAll' })
          e.run({ cmd: 'delete', word: false })
          for (const [i, line] of text.replace(/\r\n?/g, '\n').split('\n').entries()) {
            if (i) e.run({ cmd: 'enter' })
            if (align) e.run({ cmd: 'align', to: align })
            for (const part of line.split(/(\{pages?\})/)) {
              if (part === '{page}' || part === '{pages}') e.run({ cmd: 'pageField', field: part === '{page}' ? 'PAGE' : 'NUMPAGES' })
              else if (part) e.run({ cmd: 'insertText', text: part })
            }
          }
        })
      } finally {
        // The other tools work in the body.
        e.run({ cmd: 'exitHeaderFooter' })
      }
      return { text: `${text ? `Set the ${which}` : `Emptied the ${which}`}${was ? `, which said “${clip(was)}”` : ''}. view_document shows it.` }
    }
    case 'edit_picture': {
      const n = need(at('paragraph'), 'paragraph')
      const which = int(args, 'picture') ?? 1
      const like = at('like')
      if (like !== undefined && drawing.part !== undefined) throw new ToolError('like is for a whole group. Give part with fill, outline or effects instead.')
      if (like !== undefined) selectObject(e, like, int(args, 'like_picture') ?? 1)
      const look = like === undefined ? null : e.copyFormat()
      if (like !== undefined && !look) throw new ToolError(`What’s in paragraph ${like} has no look to copy.`)
      const now = selectObject(e, n, which)
      if (bool(args, 'delete')) {
        if (!e.state.image && !e.state.drawing) throw new ToolError(`That’s no picture or shape in paragraph ${n}.`)
        grouped(e, () => deleteDrawing(e, drawing.part))
        return { text: 'Took it out.', after: afterParas(e, n, n, history) }
      }
      const alt = altArg(args, now)
      if (alt?.decorative && !e.state.decorates) throw new ToolError('That’s a shape from an older Word, which can’t be marked decorative. Give it alt_text.')
      const cropped = ['left', 'top', 'right', 'bottom'].some((k) => args[k] !== undefined) || args.reset === true
      const resized = args.width !== undefined || args.height !== undefined
      const inText = !!e.state.image
      const more = drawingAsked(drawing)
      return grouped(e, () => {
        if (look && !e.paintFormat(look, false)) throw new ToolError(`What’s in paragraph ${n} can’t take that look.`)
        // A picture in the text has its size and crop from commands of its own.
        const own = cropped || (resized && inText) || !(resized || more || alt || look)
        const answer = own ? shapePicture(e, args, n, which, selectPicture(e, n, which)) : { text: 'Done.', after: () => pictureNow(e, n, which) }
        if (alt) e.run({ cmd: 'altText', alt })
        if (more || (resized && !own)) changeDrawing(e, drawing, own)
        if (drawing.text !== undefined) writeInShape(e, drawing.text)
        return answer
      })
    }
    case 'insert_shape': {
      const n = need(at('paragraph'), 'paragraph')
      checkLook(args)
      select(e, [para(paras, n).path, 0])
      grouped(e, () => insertShape(e, drawing, () => applyFormat(e, args)))
      return { text: `Put it in, anchored to paragraph ${n}.`, after: () => pictureNow(e, n, 1) }
    }
    case 'add_picture': {
      const what = 'after (the paragraph to put it after, by number or id; 0 for the start)'
      need(at('after'), what)
      const got = await whileOpen(e, pictureBytes(args, local))
      const type = pictureType(got.bytes)
      if (!type) throw new ToolError('That isn’t a picture Writan can put in a document.')
      const pic = await whileOpen(e, scaledPicture(got.bytes, type, 2400, 2400))
      // Where it goes once the picture is ready: others may have changed the document meanwhile.
      const now = paragraphsOf(e)
      const after = need(at('after', false, now), what)
      if (after < 0 || after > now.length) throw new ToolError(`after is a paragraph number from 0 to ${now.length}.`)
      const n = after + 1
      const w = num(args, 'width')
      const h = num(args, 'height')
      const alt = altArg(args, { text: '', decorative: false })
      grouped(e, () => {
        if (after === 0) {
          select(e, [para(now, 1).path, 0])
          e.run({ cmd: 'enter' })
          select(e, [paragraphsOf(e)[0].path, 0])
        } else {
          const p = para(now, after)
          select(e, [p.path, p.text.length])
          e.run({ cmd: 'enter' })
        }
        e.doc.insertImage(pic.bytes, pic.type, pic.width, pic.height)
        e.refresh()
        if (w !== undefined || h !== undefined) {
          const img = selectPicture(e, n, 1)
          const ww = w !== undefined ? w * EMU : (img.widthEmu * (h! * EMU)) / img.heightEmu
          const hh = h !== undefined ? h * EMU : (img.heightEmu * (w! * EMU)) / img.widthEmu
          e.run({ cmd: 'imageSize', widthEmu: Math.round(ww), heightEmu: Math.round(hh) })
        }
        if (alt) {
          selectPicture(e, n, 1)
          e.run({ cmd: 'altText', alt })
        }
      })
      return { text: `Put the picture in as paragraph ${n}.`, after: () => pictureNow(e, n, 1) }
    }
  }
  throw new ToolError(`${name} isn’t for Word documents.`)
}

/** What edit_picture does to a selected picture's size and crop. */
function shapePicture(e: WordEngine, args: Args, n: number, which: number, img: ReturnType<typeof selectPicture>): Answer {
  if (args.reset === true) {
    const c = img.crop
    let uncropped = { w: img.widthEmu, h: img.heightEmu }
    grouped(e, () => {
      // Uncropped first, at the scale it shows now; then its own size where Writan knows it.
      if (c.left || c.top || c.right || c.bottom) {
        const w = img.widthEmu / Math.max(0.01, 1 - (c.left + c.right) / 100)
        const h = img.heightEmu / Math.max(0.01, 1 - (c.top + c.bottom) / 100)
        e.run({ cmd: 'cropImage', left: 0, top: 0, right: 0, bottom: 0, widthEmu: Math.round(w), heightEmu: Math.round(h) })
        uncropped = { w: Math.round(w), h: Math.round(h) }
      }
      e.run({ cmd: 'resetImageSize' })
    })
    // Only a size that changed is known to be the picture's own (Writan can't read some kinds').
    const now = e.state.image
    const sized = now && (Math.abs(now.widthEmu - uncropped.w) > 1 || Math.abs(now.heightEmu - uncropped.h) > 1)
    const text = sized ? 'Uncropped, and back to its own size.' : 'Uncropped. Its size is as below; give width or height to change it.'
    return { text, after: () => pictureNow(e, n, which) }
  }
  const w0 = num(args, 'width')
  const h0 = num(args, 'height')
  const sides = ['left', 'top', 'right', 'bottom'].map((k) => num(args, k))
  if (w0 === undefined && h0 === undefined && sides.every((v) => v === undefined)) throw new ToolError('Give width, height, left, top, right, bottom, reset, like, alt_text or decorative.')
  let w = img.widthEmu
  let h = img.heightEmu
  if (w0 !== undefined) w = w0 * EMU
  if (h0 !== undefined) h = h0 * EMU
  if (w0 !== undefined && h0 === undefined) h = (img.heightEmu * w) / img.widthEmu
  if (h0 !== undefined && w0 === undefined) w = (img.widthEmu * h) / img.heightEmu
  if (sides.every((v) => v === undefined)) {
    if (!img.canResize) throw new ToolError('That picture can’t be resized here.')
    e.run({ cmd: 'imageSize', widthEmu: Math.round(w), heightEmu: Math.round(h) })
  } else {
    if (!img.canCrop) throw new ToolError('That picture can’t be cropped here.')
    const was = [img.crop.left, img.crop.top, img.crop.right, img.crop.bottom].map((v) => v / 100)
    const crop = sides.map((v, i) => {
      if (v !== undefined && (v < 0 || v >= 1)) throw new ToolError('left, top, right and bottom are shares of the picture, from 0 to under 1, like 0.1.')
      return v ?? was[i]
    })
    if (crop[0] + crop[2] > 0.98 || crop[1] + crop[3] > 0.98) throw new ToolError('That would cut away the whole picture.')
    // Unless a size is given, the picture keeps its scale and shows a different part of itself.
    if (w0 === undefined && h0 === undefined) {
      const full = [img.widthEmu / Math.max(0.01, 1 - was[0] - was[2]), img.heightEmu / Math.max(0.01, 1 - was[1] - was[3])]
      w = full[0] * (1 - crop[0] - crop[2])
      h = full[1] * (1 - crop[1] - crop[3])
    }
    e.run({ cmd: 'cropImage', left: crop[0] * 100, top: crop[1] * 100, right: crop[2] * 100, bottom: crop[3] * 100, widthEmu: Math.round(w), heightEmu: Math.round(h) })
  }
  return { text: 'Done.', after: () => pictureNow(e, n, which) }
}

function pictureNow(e: WordEngine, n: number, which: number): string {
  try {
    const alt = selectObject(e, n, which)
    const img = e.state.image
    if (!img) return `\nThe drawing in paragraph ${n} is ${[drawingNow(e), altNow(alt) || 'no alt text'].filter(Boolean).join(', ')}.`
    const c = img.crop
    const cropped = [c.left && `${Math.round(c.left)}% left`, c.top && `${Math.round(c.top)}% top`, c.right && `${Math.round(c.right)}% right`, c.bottom && `${Math.round(c.bottom)}% bottom`].filter(Boolean)
    return `\nThe picture in paragraph ${n} is now ${Math.round(img.widthEmu / EMU)} × ${Math.round(img.heightEmu / EMU)} pixels${cropped.length ? `, cropped ${cropped.join(', ')}` : ''}${altNow(e.state.alt) && `, ${altNow(e.state.alt)}`}.`
  } catch {
    return ''
  }
}

// ── Seeing

/** `type` is the picture's: JPEG for agents, PNG for `writan render`, which can make it up to `widest` pixels wide. */
export async function viewPage(e: WordEngine, args: Args, type: 'image/jpeg' | 'image/png' = 'image/jpeg', widest = 2000): Promise<Answer> {
  const total = e.state.page.total
  const n = int(args, 'page') ?? 1
  if (n < 1 || n > total) throw new ToolError(`There’s no page ${n}; the document has ${plural(total, 'page')}.`)
  const paint = () => whileOpen(e, e.withFonts(() => e.paint(n - 1, true)))
  let p = await paint()
  if (!(await e.drewWhole().catch(() => true))) p = await paint()
  if (!p) throw new ToolError('That page couldn’t be drawn.')
  const want = Math.min(widest, Math.max(200, num(args, 'width') ?? 1000))
  const canvas = await draw({ width: p.width, height: p.height, items: p.items, styles: e.styles, media: e.media }, want / p.width)
  const { width: w, height: h } = canvas
  return { text: `Page ${n} of ${total}, ${w} × ${h}.`, pictures: [await canvasPicture(canvas, type)] }
}

// ── What changed, for wait_for_changes

/** find_text in a Word document: each paragraph with a match, by number. */
export function findInWord(e: WordEngine, find: string, matchCase: boolean): string {
  let total = 0
  const paras = paragraphsOf(e)
  const ids = idsOf(paras.map((p) => p.text))
  const places = paras.flatMap((p, i) => {
    const hit = found(shown(p.text), find, matchCase)
    if (!hit) return []
    total += hit.count
    return [`${label(i + 1, ids[i])}${hit.count > 1 ? ` (${hit.count} times)` : ''} ${hit.around}`]
  })
  return foundAnswer(find, places, total)
}

export const snapshotWord = (e: WordEngine) => paragraphsOf(e).map((p) => p.text)

/** The paragraphs that differ, from the first change to the last; `full` gives them whole, however many. */
export function wordChanges(a: string[], b: string[], full = false): string {
  let start = 0
  while (start < a.length && start < b.length && a[start] === b[start]) start++
  let endA = a.length - 1
  let endB = b.length - 1
  while (endA >= start && endB >= start && a[endA] === b[endB]) {
    endA--
    endB--
  }
  if (start > endB && start > endA) return 'The text is the same as before (the change was to formatting, styles or something else).'
  const out: string[] = []
  const removed = endA - start + 1
  const added = endB - start + 1
  if (added > 0) {
    const ids = idsOf(b)
    const most = full ? 500 : 12
    const shownLines = b.slice(start, endB + 1).map((t, k) => `${label(start + k + 1, ids[start + k])} ${full ? shown(t) : clip(shown(t), 300)}`)
    out.push(`${added === 1 ? `Paragraph ${start + 1} is` : `Paragraphs ${start + 1}–${endB + 1} are`} now:`, ...shownLines.slice(0, most))
    if (shownLines.length > most) out.push(`(and ${shownLines.length - most} more${full ? '' : '; full: true gives up to 500, whole'})`)
  }
  if (removed > added) out.push(`${plural(removed - added, 'paragraph')} fewer than before.`)
  return out.join('\n')
}
