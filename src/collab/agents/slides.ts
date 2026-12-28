// What an agent can do in a presentation: read it, see its slides, and do what people do in the
// editor: write and format text, move, resize, crop and restack shapes and pictures, add and
// delete them, and add, move, copy and hide slides. Each edit is the editor's own command, and
// answers with the shape or slide as it is once everyone has the change.

import { dateField } from '../../engine/dates'
import { intoBox, outOfBox } from '../../engine/frame'
import { mapped, type Path, readOutline, writePath } from '../../engine/freeform/path'
import type { FillLook, LooksPatch } from '../../engine/looks'
import { DESIGNS } from '../../engine/slides/designs'
import type { ChartGrouping, ChartInfo, ChartKind, ChartTable, Element, Footers, SlideComment, SlideCommentOp, SlidesEngine } from '../../engine/slides/engine'
import { ANIMATE_SLIDE, animateSlide, animationLines } from './animations'
import { ALT, altArg, altNow, type Answer, type Args, bool, BOX, canvasPicture, clip, doc, found, foundAnswer, grouped, hexColor, int, need, num, plural, str, TEXT_FORMAT, type Tool, ToolError, whileOpen } from './common'
import { boxesLike } from '../../check/titles'
import { tableOf } from '../../editors/pptx/chartKinds'
import { SHAPE_GROUPS } from '../../editors/shapes/shapes'
import { draw, type Mark, naturalSize } from './picture'
import { BACKGROUND_ARG, fillArg, LOOK_ARGS, looksArg } from './looks'
import { pictureBytes, pictureType, scaledPicture } from './pictures'

const slide = { type: ['integer', 'string'], description: 'From 1, or the name of a layout or master.' }
const number = { type: 'integer', description: 'From 1.' }
const shape = { type: 'string', description: 'Its id, like "4".' }
const shapes = { type: 'array', items: { type: 'string' }, description: 'Ids, like ["4", "7"].' }
const KIND = 'rectangle, rounded rectangle, oval, triangle, diamond, star, arrow, line, or any other of Office’s preset shapes by its name in the file, like "hexagon", "chevron", "wedgeRoundRectCallout", "flowChartDecision" or "bentConnector3".'
const cropSides = {
  left: { type: 'number', description: 'The share to crop, 0 to under 1.' },
  top: { type: 'number', description: 'The share to crop.' },
  right: { type: 'number', description: 'The share to crop.' },
  bottom: { type: 'number', description: 'The share to crop.' },
}
const box = { x: BOX.x, y: BOX.y, width: BOX.width, height: BOX.height }

const PATH = 'Its outline, in slide pixels, as an SVG path with only absolute M, L, C and Z: "M 100 300 C 150 200 250 200 300 300 L 200 400 Z". M again starts another line of the same shape.'
const CHART_KINDS: ChartKind[] = ['column', 'bar', 'line', 'area', 'pie', 'doughnut', 'scatter']
const CHART_GROUPINGS: Record<string, ChartGrouping> = { standard: 'standard', stacked: 'stacked', percent: 'percentStacked' }
const LEGENDS = ['none', 'right', 'bottom', 'top', 'left']
const COMMENT_ACTIONS = ['add', 'reply', 'edit', 'resolve', 'reopen', 'react', 'assign', 'delete']

export const SLIDES_TOOLS: Tool[] = [
  {
    name: 'add_slide',
    description:
      'PowerPoint: adds a slide after `after`, or at the end, and returns its number and shapes. With `copy`, copies that slide and its notes to right after it instead.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        after: { type: 'integer', description: '0 for the start. Default: the end.' },
        layout: { type: 'string', description: 'As read_document lists them.' },
        title: { type: 'string', description: 'For the title placeholder.' },
        body: { type: 'string', description: 'For the body placeholder.' },
        copy: { type: 'integer', description: 'A slide to copy instead.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'edit_slide',
    description: 'PowerPoint: changes a slide’s layout, background, whether the slideshow skips it, its notes, or its position. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide: number,
        layout: { type: 'string', description: 'As read_document lists them.' },
        background: BACKGROUND_ARG,
        hidden: { type: 'boolean', description: 'Skipped in the slideshow.' },
        notes: { type: 'string', description: 'Replaces the speaker notes.' },
        to: { type: 'integer', description: 'Its new number.' },
      },
      required: ['document', 'slide'],
    },
  },
  {
    name: 'delete_slide',
    description: 'PowerPoint: deletes a slide.',
    inputSchema: { type: 'object', properties: { document: doc, slide: number }, required: ['document', 'slide'] },
  },
  {
    name: 'comment_slide',
    description: 'PowerPoint: adds a comment to a slide, a shape or some of its words, or answers, changes, resolves, reacts to, assigns or deletes one. read_document lists them.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide: number,
        action: { type: 'string', enum: COMMENT_ACTIONS, description: 'Default add.' },
        comment: { type: 'integer', description: 'Its number on the slide, from 1. Not for add.' },
        shape: { type: 'string', description: 'For add: the shape it’s on. Default: the slide.' },
        words: { type: 'string', description: 'For add: the words in the shape it’s on.' },
        text: { type: 'string', description: 'For add, reply and edit, which changes your own last one in the thread.' },
        emoji: { type: 'string', description: 'For react: like "👍". Yours is taken back if it’s there already.' },
        assign_to: { type: 'string', description: 'For assign: a name, or "" for nobody.' },
        due: { type: 'string', description: 'For assign: a day like "2027-01-31", or "" for none.' },
        done: { type: 'boolean', description: 'For assign: whether it’s done.' },
      },
      required: ['document', 'slide'],
    },
  },
  ANIMATE_SLIDE,
  {
    name: 'edit_section',
    description: 'PowerPoint: adds, renames, moves or removes a section of slides. Give `before` to add one, or `section` to change one that’s there.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        before: { type: 'integer', description: 'Adds a section that starts at this slide.' },
        section: { type: 'integer', description: 'Its number, from 1, as read_document lists them.' },
        name: { type: 'string', description: 'Its new name.' },
        to: { type: 'integer', description: 'Its new number. Its slides move with it.' },
        remove: { type: 'string', enum: ['section', 'section and slides'], description: '"section" leaves its slides in the one before.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'set_footers',
    description: 'PowerPoint: shows, changes or takes away the slide number, date and footer text. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide: { type: 'integer', description: 'Default: every slide.' },
        number: { type: 'boolean', description: 'The slide’s number.' },
        date: { type: 'string', description: '"today" to keep it up to date, other text as it is, or "" for none.' },
        footer: { type: 'string', description: 'Or "" for none.' },
        on_title_slides: { type: 'boolean', description: 'false keeps them all off title slides.' },
        first_number: { type: 'integer', description: 'The first slide’s number.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'set_slide_size',
    description: 'PowerPoint: changes the size of every slide, and scales what’s on them.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        width: { type: 'number', description: 'In inches, 1 to 56. Widescreen is 13.333 × 7.5, and 4:3 is 10 × 7.5.' },
        height: { type: 'number', description: 'In inches.' },
        scale: { type: 'string', enum: ['fit', 'fill'], description: 'fit (the default) keeps everything on the slide. fill keeps it larger, and some may run past the edges.' },
      },
      required: ['document', 'width', 'height'],
    },
  },
  {
    name: 'edit_layout',
    description:
      'PowerPoint: changes a layout or master, for every slide on it, or adds, copies or deletes one. The shape tools change what’s on it: give its name as their `slide`. Text formatting set there is what slides get.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        layout: { type: 'string', description: 'The name of a layout or master, as read_document lists them. A new layout goes after it.' },
        add: { type: 'string', enum: ['layout', 'master', 'copy'], description: 'Adds one first, which the rest is for.' },
        name: { type: 'string', description: 'Its new name.' },
        background: BACKGROUND_ARG,
        placeholder: { type: 'string', enum: ['title', 'body', 'obj', 'pic', 'tbl', 'chart'], description: 'Adds a place for this on a layout. obj takes anything.' },
        to: { type: 'integer', description: 'Its new place, from 1: a layout’s among its master’s, a master’s among the masters.' },
        delete: { type: 'boolean', description: 'Only one no slide is on.' },
      },
      required: ['document', 'layout'],
    },
  },
  {
    name: 'edit_theme',
    description: 'PowerPoint: changes the colors and fonts of a theme, for everything that uses them. Give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        master: { type: 'string', description: 'The master it’s for. Default: the first.' },
        colors: { type: 'object', description: 'By slot: dk1 (text), lt1 (background), dk2, lt2, accent1 to accent6, hlink, folHlink. Like {"accent1": "#1F4E79"}.', additionalProperties: { type: 'string' } },
        heading_font: { type: 'string' },
        body_font: { type: 'string' },
      },
      required: ['document'],
    },
  },
  {
    name: 'add_shape',
    description:
      'PowerPoint: adds a text box, shape or table in front of the others, and returns its id. It goes in the middle unless x and y are given.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide,
        kind: { type: 'string', description: `text box, table, freeform (with path), ${KIND}` },
        path: { type: 'string', description: `For a freeform: ${PATH.replace('Its', 'its')} It says where the shape goes.` },
        text: { type: 'string', description: 'Not for a line or table.' },
        rows: { type: 'integer', description: 'Table: 1 to 50. Default 2.' },
        columns: { type: 'integer', description: 'Table: 1 to 20. Default 2.' },
        ...box,
        ...TEXT_FORMAT,
        ...LOOK_ARGS,
      },
      required: ['document', 'slide', 'kind'],
    },
  },
  {
    name: 'set_slide_chart',
    description:
      'PowerPoint: adds a chart with its own data to a slide and returns its id, or changes the chart `shape`. Give only what changes. read_document shows a chart’s data.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide,
        shape: { type: 'string', description: 'The chart to change. Leave it out to add one.' },
        data: {
          type: 'array',
          items: { type: 'array', items: { type: ['string', 'number', 'null'] } },
          description: 'All of it, like [["", "North", "South"], ["Q1", 12, 9], ["Q2", 15, 11]]: the series’ names first, then a row for each category, or for a scatter or bubble chart each x.',
        },
        sizes: { type: 'array', items: { type: 'array', items: { type: ['number', 'null'] } }, description: 'For a bubble chart, with data: a list of sizes for each series, a row each.' },
        kind: { type: 'string', enum: CHART_KINDS, description: 'Default column.' },
        grouping: { type: 'string', enum: Object.keys(CHART_GROUPINGS), description: 'percent stacks to 100%.' },
        title: { type: 'string', description: '"" removes it.' },
        x_title: { type: 'string', description: 'The category axis’s. "" removes it.' },
        y_title: { type: 'string', description: 'The value axis’s. "" removes it.' },
        legend: { type: 'string', enum: LEGENDS, description: 'Where it goes.' },
        colors: { type: 'array', items: { type: ['string', 'null'] }, description: 'Per series, like "#4472C4"; null to leave it.' },
        ...box,
      },
      required: ['document', 'slide'],
    },
  },
  {
    name: 'set_shape_text',
    description: 'PowerPoint: replaces a shape’s text, keeping its formatting.',
    inputSchema: { type: 'object', properties: { document: doc, slide, shape, text: { type: 'string', description: 'One paragraph per line.' } }, required: ['document', 'slide', 'shape', 'text'] },
  },
  {
    name: 'set_table_text',
    description: 'PowerPoint: writes cells of table `shape` from `row` and `column` on. The table grows to fit.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide,
        shape,
        row: { type: 'integer', description: 'Default 1.' },
        column: { type: 'integer', description: 'Default 1.' },
        cells: { type: 'array', items: { type: 'array', items: { type: 'string' } }, description: 'Rows of cell text, like [["Dish", "Price"]].' },
      },
      required: ['document', 'slide', 'shape', 'cells'],
    },
  },
  {
    name: 'edit_shape',
    description:
      'PowerPoint: moves, resizes, rotates, flips or restacks a shape, makes it another shape, sets its fill, outline and effects or copies another shape’s look, or sets its slideshow link or alt text. Give only what changes. Returns where it is and what it overlaps.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide,
        shape,
        ...box,
        keep_proportions: { type: 'boolean', description: 'With only width or height, scale the other. Default true.' },
        rotation: { type: 'number', description: 'Degrees clockwise.' },
        flip_horizontal: { type: 'boolean', description: 'Mirrored left to right.' },
        flip_vertical: { type: 'boolean', description: 'Upside down.' },
        kind: { type: 'string', description: `Makes it another shape: ${KIND}` },
        path: { type: 'string', description: `${PATH} Gives any shape or line that outline and place. read_document shows a freeform’s.` },
        adjust: { type: 'object', description: 'What its yellow handles change, like {"adj1": 30000}: how round its corners are, how long an arrow’s head. A wrong name answers with the ones it has.', additionalProperties: { type: 'number' } },
        layer: { type: 'string', enum: ['front', 'forward', 'backward', 'back'], description: 'forward and backward move one step.' },
        like: { type: 'string', description: 'A shape on the slide to copy the look of (fill, outline, effects and text, or a table’s style and cells), before the rest.' },
        ...LOOK_ARGS,
        link: { type: 'string', description: 'What a click does in the slideshow: a web address, "slide 3", "next slide", "previous slide", "first slide", "last slide", "last slide shown", "end show", or "" for nothing.' },
        ...ALT,
      },
      required: ['document', 'slide', 'shape'],
    },
  },
  {
    name: 'crop_picture',
    description:
      'PowerPoint: crops a picture. `fit: "fill"` fills its frame without stretching. `fit: "fit"` shows it whole and shrinks the frame to match. Or give left, top, right and bottom.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        slide,
        shape,
        fit: { type: 'string', enum: ['fill', 'fit'] },
        keep: { type: 'string', enum: ['center', 'top', 'bottom', 'left', 'right'], description: 'With fit "fill": the part to keep.' },
        ...cropSides,
      },
      required: ['document', 'slide', 'shape'],
    },
  },
  {
    name: 'copy_shapes',
    description: 'PowerPoint: copies shapes to `to_slide`, or onto the same slide, and returns the copies’ ids.',
    inputSchema: {
      type: 'object',
      properties: { document: doc, slide, shapes, to_slide: { ...slide, description: 'Default: the same slide.' } },
      required: ['document', 'slide', 'shapes'],
    },
  },
  {
    name: 'group_shapes',
    description: 'PowerPoint: groups shapes so they move together, and returns the group’s id.',
    inputSchema: { type: 'object', properties: { document: doc, slide, shapes: { ...shapes, description: 'At least two.' } }, required: ['document', 'slide', 'shapes'] },
  },
  {
    name: 'ungroup_shapes',
    description: 'PowerPoint: splits a group into its shapes and returns their ids.',
    inputSchema: { type: 'object', properties: { document: doc, slide, group: { type: 'string', description: 'The group’s id.' } }, required: ['document', 'slide', 'group'] },
  },
  {
    name: 'delete_shapes',
    description: 'PowerPoint: deletes shapes.',
    inputSchema: { type: 'object', properties: { document: doc, slide, shapes }, required: ['document', 'slide', 'shapes'] },
  },
]

// ── Reading

/** A chart's kind, titles and data, as read_document shows them. */
function chartLines(chart: ChartInfo, depth: number): string[] {
  const { kind, grouping, title, axes, legend, series } = chart
  const about = [kind ? `${grouping === 'stacked' ? 'stacked ' : grouping === 'percentStacked' ? '100% stacked ' : ''}${kind} chart` : 'chart', title && `titled “${title}”`, axes?.[0] && `x axis “${axes[0]}”`, axes?.[1] && `y axis “${axes[1]}”`, kind && `legend ${legend ?? 'none'}`]
  const { categories } = tableOf(chart)
  // The group a row is in, and a bubble's size, in brackets beside what they're about.
  const own = new Set(series.map((s) => s.categories.join())).size > 1 && series.every((s) => s.numeric)
  const group = (i: number) => (chart.groups ?? []).map((g) => `${g.slice(0, i + 1).findLast(Boolean) ?? ''} / `).join('')
  const value = (s: ChartInfo['series'][number], i: number) => `${own ? `x ${s.categories[i] ?? ''}: ` : ''}${s.values[i] ?? ''}${s.sizes[i] ? ` (size ${s.sizes[i]})` : ''}`
  const rows = categories.slice(0, 40).map((c, i) => [own ? i + 1 : group(i) + c, ...series.map((s) => value(s, i))].join(' | '))
  const pad = '  '.repeat(depth)
  return [`${pad}${about.filter(Boolean).join('; ')}`, `${pad}data: ${['', ...series.map((s) => s.name)].join(' | ')}`, ...rows.map((r) => `${pad}  ${r}`), ...(categories.length > 40 ? [`${pad}  and ${categories.length - 40} more rows`] : [])]
}

function chartTable(given: unknown): Pick<ChartTable, 'categories' | 'series'> {
  if (!Array.isArray(given) || given.length < 2 || !given.every(Array.isArray)) throw new ToolError('data is a list of rows: the series’ names, then at least one row with a category and its values.')
  const [head, ...rows] = given as unknown[][]
  const width = Math.max(...given.map((row: unknown[]) => row.length))
  if (width < 2) throw new ToolError('data needs at least one series beside the categories.')
  const value = (v: unknown, row: number) => {
    if (v === null || v === undefined || v === '') return null
    const n = Number(v)
    if (!Number.isFinite(n)) throw new ToolError(`“${String(v)}” in row ${row + 2} of data isn’t a number.`)
    return n
  }
  const series = Array.from({ length: width - 1 }, (_, i) => ({ name: String(head[i + 1] ?? `Series ${i + 1}`), values: rows.map((row, n) => value(row[i + 1], n)) }))
  return { categories: rows.map((row) => String(row[0] ?? '')), series }
}

function chartSizes(given: unknown, data: Pick<ChartTable, 'categories' | 'series'> | undefined): (number | null)[][] {
  const fits = data && Array.isArray(given) && given.length === data.series.length && given.every((l) => Array.isArray(l) && l.length === data.categories.length && l.every((v) => v === null || (typeof v === 'number' && Number.isFinite(v))))
  if (!fits) throw new ToolError('sizes goes with data, and is a list of numbers for each series, one for each row.')
  return given as (number | null)[][]
}

function setChart(e: SlidesEngine, args: Args): Answer {
  const i = placeIndex(e, args.slide)
  const given = str(args, 'shape')
  const one = <T extends string>(name: string, all: readonly T[]) => {
    const v = str(args, name)
    if (v !== undefined && !all.includes(v as T)) throw new ToolError(`${name} is ${all.join(', ')}.`)
    return v as T | undefined
  }
  const kind = one('kind', CHART_KINDS)
  const grouping = one('grouping', Object.keys(CHART_GROUPINGS))
  const legend = one('legend', LEGENDS)
  const data = args.data === undefined ? undefined : chartTable(args.data)
  const colors = (Array.isArray(args.colors) ? args.colors : []).map((c) => (c === null ? null : hexColor(String(c), 'A color')))
  checkSize(args)
  const was = given ? e.chartInfo(i, Number(findShape(e, i, given).el.id)) : null
  if (given && !was) throw new ToolError(`Shape "${given}" isn’t a chart.`)
  // All of it before anything changes, as what's done by then would stay.
  if (was?.newer && was.grows && (kind || grouping || (data && !was.growsSeries && data.series.length !== was.series.length))) throw new ToolError(`This kind of chart can’t become another${was.growsSeries ? '' : ', and shows one series. Its rows can change'}.`)
  if (was && !was.growsSeries && was.grows && (kind || grouping || (data && data.series.length !== was.series.length))) throw new ToolError(`A stock chart keeps its kind and its ${was.series.length} series. Its rows can change.`)
  if (was && !was.grows && (data || kind || grouping)) throw new ToolError('Writan can’t change this chart’s kind, or how much data it has.')
  if (was && !was.kind && !kind && legend) throw new ToolError('Writan can’t move this chart’s legend.')
  const to = kind ?? (was ? was.kind : 'column')
  const round = to === 'pie' || to === 'doughnut'
  if ((round || (was && !was.axes && !kind)) && (str(args, 'x_title') ?? str(args, 'y_title')) !== undefined) throw new ToolError('This kind of chart has no axes to title.')
  const bubbles = was?.series.some((s) => s.sizes.length > 0)
  const sizes = args.sizes === undefined ? undefined : chartSizes(args.sizes, data)
  if (sizes && (!bubbles || kind)) throw new ToolError('Only a bubble chart has sizes.')
  const count = data?.series.length ?? was?.series.length ?? (round || to === 'scatter' ? 1 : 3)
  if (colors.length > count) throw new ToolError(`colors has ${colors.length}, and the chart has ${plural(count, 'series', 'series')}.`)
  for (const k of ['x', 'y']) num(args, k)
  e.run({ cmd: 'setActive', index: i })
  let id = given
  grouped(e, () => {
    id ??= e.run<string>({ cmd: 'insertChart', kind: kind ?? 'column', grouping: grouping && CHART_GROUPINGS[grouping] })
    const edit = (field: string, value: string, series = 0) => {
      if (!e.run<boolean>({ cmd: 'editChart', id: Number(id), edit: { field, value, series } })) throw new ToolError(`Writan can’t change this chart’s ${field === 'table' ? 'kind or how much data it has' : field}.`)
    }
    const chart = e.chartInfo(i, Number(id))!
    if (data || (given && (kind || grouping))) {
      const table = tableOf(chart)
      // The first series and rows stay the ones they were, with their looks, sizes and groups.
      const next = data && {
        categories: data.categories,
        groups: table.groups?.map((g) => data.categories.map((_, n) => g[n] ?? '')),
        series: data.series.map((s, n) => ({ ...s, sizes: bubbles ? (sizes?.[n] ?? data.categories.map((_, m) => table.series[n]?.sizes?.[m] ?? 1)) : undefined })),
        tracked: false,
      }
      edit('table', JSON.stringify({ ...table, ...next, ...(kind && { kind }), ...(grouping && { grouping: CHART_GROUPINGS[grouping] }) }))
    }
    // A new chart of one series is titled after it, as PowerPoint's are.
    const title = str(args, 'title') ?? (!given && data && chart.title ? data.series[0].name : undefined)
    if (title !== undefined) edit('title', title)
    const [x, y] = [str(args, 'x_title'), str(args, 'y_title')]
    if (x !== undefined) edit('categoryTitle', x)
    if (y !== undefined) edit('valueTitle', y)
    if (legend) edit('legend', legend)
    colors.forEach((hex, n) => hex && edit('color', hex, n))
    const el = findShape(e, i, id).el
    const b = boxFrom(args, el, false)
    if ([args.x, args.y, args.width, args.height].some((v) => v !== undefined)) e.run({ cmd: 'setBox', id: Number(id), x: b.x, y: b.y, w: b.w, h: b.h, rot: el.rotation })
  })
  const after = () => {
    const chart = i < e.slides.length || i >= DESIGNS ? e.chartInfo(i, Number(id)) : null
    return `${afterShape(e, i, id!, true)()}${chart ? `\n${chartLines(chart, 1).join('\n')}` : ''}`
  }
  return { text: given ? 'Changed the chart.' : `Added chart "${id}".`, after }
}

const elementsOf = (e: SlidesEngine, i: number) => JSON.parse(e.doc.elements(i)) as Element[]

const r = (v: number) => Math.round(v)
const pct = (v: number) => `${Math.round(v * 100)}%`

const KINDS: Record<string, string> = { text: 'text', shape: 'shape', connector: 'line', image: 'picture', table: 'table', group: 'group', other: 'object' }

/** One shape, as read_document and the edits' answers show it. */
export function shapeLine(el: Element, depth = 1): string {
  const bits: string[] = [`${'  '.repeat(depth)}- shape "${el.id}" ${KINDS[el.type] ?? el.type}${el.placeholder ? ` (${el.placeholder} placeholder)` : ''} “${el.name}”`]
  let where = `at x ${r(el.x)}, y ${r(el.y)}, ${r(el.width)} × ${r(el.height)}`
  if (el.rotation) where += `, turned ${r(el.rotation)}°`
  if (el.flipHorizontal || el.flipVertical) where += `, flipped ${[el.flipHorizontal && 'horizontally', el.flipVertical && 'vertically'].filter(Boolean).join(' and ')}`
  const looks: string[] = [where]
  if (el.crop && el.crop.some((v) => v > 0.0005)) {
    const [l, t, rr, b] = el.crop
    looks.push(`cropped ${[l && `${pct(l)} left`, t && `${pct(t)} top`, rr && `${pct(rr)} right`, b && `${pct(b)} bottom`].filter(Boolean).join(', ')}`)
  }
  if (el.preset && el.preset !== 'rect' && el.preset !== 'line') looks.push(`${el.preset}${el.adjust ? ` (${el.adjust.map(([name, v]) => `${name} ${v}`).join(', ')})` : ''}`)
  const s = el.shapeStyle
  if (s && el.type !== 'text') {
    if (s.fillKind) looks.push(`${s.fillKind} fill`)
    else if (s.fillMode === 'solid' && s.fillColor) looks.push(`fill ${s.fillColor}`)
    if (s.strokeWidth > 0 && s.strokeColor) looks.push(`outline ${s.strokeColor} ${s.strokeWidth}pt`)
    if (s.effects) looks.push(`with ${s.effects.join(', ')}`)
  }
  const t = el.textStyle ?? el.table?.textStyle
  if (t && (el.text || el.table)) {
    const f = [t.fontFamily, t.fontSize ? `${t.fontSize}pt` : null, t.bold && 'bold', t.italic && 'italic', t.underline && 'underlined', t.color, t.align !== 'left' ? t.align : null].filter(Boolean)
    looks.push(`text ${f.join(' ')}`)
  }
  if (el.table) looks.push(`${el.table.rows} rows × ${el.table.columns} columns`)
  if (el.link?.url) looks.push(`links to ${el.link.url}`)
  if (el.jump) looks.push(`a click goes to ${Object.entries(PLACES).find(([, place]) => place === el.jump)?.[0] ?? 'a slide'}`)
  if (altNow(el.alt)) looks.push(altNow(el.alt))
  bits.push(`: ${looks.join('; ')}`)
  if (el.text) bits.push(` — “${el.text.replace(/\n/g, ' / ')}”`)
  return bits.join('')
}

/** What a place is called: a slide by its number, a layout or master by its name. */
function placeName(e: SlidesEngine, i: number): string {
  if (i < DESIGNS) return `slide ${i + 1}`
  const design = e.designs[i - DESIGNS]
  return `${design?.master ? 'master' : 'layout'} “${layoutTitle(e, i)}”`
}

/** A layout's name as they're listed, with its master's when two have the same one. */
const layoutTitle = (e: SlidesEngine, i: number) => {
  const design = e.designs[i - DESIGNS]
  return e.layouts.find((l) => l.path === design?.id)?.name ?? design?.name ?? ''
}

/** The slide a number is, or the layout or master a name is. */
function placeIndex(e: SlidesEngine, given: unknown): number {
  const n = Number(given)
  if (typeof given !== 'string' || !given.trim() || !Number.isNaN(n)) return slideIndex(e, given === undefined || Number.isNaN(n) ? undefined : Math.trunc(n))
  e.run({ cmd: 'loadDesigns' })
  const is = (name: string) => name.toLowerCase() === given.trim().toLowerCase()
  const found = e.designs.find((d) => !d.master && is(layoutTitle(e, d.index))) ?? e.designs.find((d) => is(d.name))
  if (!found) throw new ToolError(`No layout or master “${given}”. ${designLine(e)}`)
  return found.index
}

/** The layouts, and each master with its theme's fonts and colors. */
function designLine(e: SlidesEngine): string {
  e.run({ cmd: 'loadDesigns' })
  const masters = e.designs.filter((d) => d.master).map((d) => {
    const { heading, body, colors } = e.themeAt(d.index)
    return `“${d.name}” (${heading} headings, ${body} text, ${Object.entries(colors).map(([slot, hex]) => `${slot} ${hex}`).join(', ')})`
  })
  return `Layouts: ${e.layouts.map((l) => l.name).join(', ')}. Masters: ${masters.join('; ')}.`
}

function slideLines(e: SlidesEngine, i: number): string[] {
  if (i >= DESIGNS) return placeLines(e, i, placeName(e, i).replace(/^./, (c) => c.toUpperCase()), '')
  const s = e.slides[i]
  const { own, color } = e.background(i)
  const lines = placeLines(e, i, `Slide ${i + 1}${s.layoutName ? ` (layout ${s.layoutName})` : ''}${own && color ? ` (background ${color})` : ''}${s.hidden ? ' (hidden)' : ''}`, s.notes)
  return [...lines, ...animationLines(e, i), ...commentLines(s.comments)]
}

/** A slide's comments, each with its number, what it's on and its replies. */
const commentLines = (comments: SlideComment[] = []) => comments.map((c, n) => `  - ${describeComment(c, n)}`)

function describeComment(c: SlideComment, n: number): string {
  const reacted = (p: SlideComment | SlideComment['replies'][number]) => (p.reactions?.length ? ` (${p.reactions.map((r) => `${r.emoji} ${r.by.join(', ')}`).join('; ')})` : '')
  const said = [c, ...c.replies].map((p) => `${p.author || 'Someone'}: ${p.text.replace(/\n/g, ' / ')}${reacted(p)}`)
  const task = c.task && ` (${[c.task.to.length && `assigned to ${c.task.to.join(', ')}`, c.task.due && `due ${c.task.due}`, c.task.done && 'done'].filter(Boolean).join(', ')})`
  const on = c.frame ? ` on shape "${c.frame}"${c.lost ? ' (what it was on is gone)' : c.range ? ` “${clip(c.quote.replace(/\n/g, ' / '), 100)}”` : ''}` : ''
  return `comment ${n + 1}${on}${c.resolved ? ' (resolved)' : ''}${task ?? ''} ${said.join(' → ')}`
}

function commentSlide(e: SlidesEngine, i: number, args: Args, author: string): Answer {
  const action = str(args, 'action') ?? 'add'
  if (!COMMENT_ACTIONS.includes(action)) throw new ToolError(`action is ${COMMENT_ACTIONS.join(', ')}.`)
  const text = action === 'add' || action === 'reply' || action === 'edit' ? need(str(args, 'text'), 'the text') : ''
  const comments = () => e.slides[i]?.comments ?? []
  let op: SlideCommentOp
  let id: string | undefined
  if (action === 'add') {
    const shape = str(args, 'shape')
    const words = str(args, 'words')
    const el = shape === undefined ? undefined : findShape(e, i, shape).el
    if (words !== undefined && !el) throw new ToolError('Give the shape the words are in.')
    if (words !== undefined && !(el!.type === 'text' || el!.type === 'shape')) throw new ToolError('Only a text box’s or shape’s words can have a comment. Leave out words to put it on the whole shape.')
    if (words && !el!.text.includes(words)) throw new ToolError(`Shape "${shape}" doesn’t say “${words}”. It says: ${clip(el!.text, 300)}`)
    op = { do: 'add', target: { frame: el?.id, range: words ? [0, 0] : undefined, quote: words ?? '' }, author, text }
  } else {
    const n = int(args, 'comment')
    const on = n === undefined ? undefined : comments()[n - 1]
    if (!on) throw new ToolError(comments().length ? `Give comment, 1 to ${comments().length}:\n${commentLines(comments()).join('\n')}` : `Slide ${i + 1} has no comments.`)
    id = on.id
    if (action === 'reply') op = { do: 'reply', on: on.id, author, text }
    else if (action === 'edit') {
      const own = [on, ...on.replies].findLast((p) => p.author === author)
      if (!own) throw new ToolError('None of that thread is yours. Reply instead.')
      op = { do: 'edit', on: on.id, post: own.id === on.id ? undefined : own.id, text }
    } else if (action === 'react') {
      const emoji = need(str(args, 'emoji'), 'the emoji')
      op = { do: 'react', on: on.id, emoji, react: !on.reactions?.some((r) => r.emoji === emoji && r.by.includes(author)), author }
    } else if (action === 'assign') {
      const [to, due, done] = [str(args, 'assign_to'), str(args, 'due'), bool(args, 'done')]
      if (to === undefined && due === undefined && done === undefined) throw new ToolError('Give assign_to, due or done.')
      if (due && !/^\d{4}-\d\d-\d\d$/.test(due)) throw new ToolError('due is a day like "2027-01-31".')
      const task = { to: to === undefined ? (on.task?.to ?? []) : to ? [to] : [], due: due === undefined ? on.task?.due : due || undefined, done: done ?? on.task?.done ?? false }
      op = { do: 'assign', on: on.id, task: task.to.length || task.due || task.done ? task : null, author }
    } else if (action === 'delete') op = { do: 'delete', on: on.id }
    else op = { do: 'resolve', on: on.id, resolved: action === 'resolve' }
  }
  const before = new Set(comments().map((c) => c.id))
  const error = e.comment(i, op)
  if (error) throw new ToolError(error)
  id ??= comments().find((c) => !before.has(c.id))?.id
  const after = () => {
    const n = comments().findIndex((c) => c.id === id)
    return n < 0 ? '' : `\nNow: ${describeComment(comments()[n], n)}`
  }
  return { text: action === 'delete' ? 'Deleted the comment.' : 'Done.', after }
}

/** The outline of a shape that isn't a preset one, unless it has a great many points. */
function pathLine(e: SlidesEngine, i: number, el: Element): string[] {
  const own = (el.type === 'shape' || el.type === 'text') && !el.preset && !el.placeholder ? e.shapePoints(el.id, i) : null
  if (!own) return []
  const lines = own.shape.flatMap((f) => f.lines)
  const points = lines.reduce((n, l) => n + l.legs.length, 0)
  return [`    path: ${points > 40 ? `${points} points, too many to show` : lines.map((l) => writePath(mapped(l, (p) => outOfBox(own.box, p)), 1)).join(' ')}`]
}

/** `path`, read, or nothing if it wasn't given. */
function pathArg(args: Args): Path[] | undefined {
  const text = str(args, 'path')
  if (text === undefined) return undefined
  const lines = readOutline(text)
  if (!lines) throw new ToolError('That path can’t be read. Give it like "M 100 300 C 150 200 250 200 300 300 L 200 400 Z", with only absolute M, L, C and Z.')
  if (['x', 'y', 'width', 'height'].some((k) => num(args, k) !== undefined)) throw new ToolError('path already says where the shape is. Leave out x, y, width and height.')
  return lines
}

/** `head`, each shape under it, and the notes. */
function placeLines(e: SlidesEngine, i: number, head: string, notes: string): string[] {
  const out = [head]
  const walk = (els: Element[], depth: number) => {
    for (const el of els) {
      out.push(shapeLine(el, depth))
      if (depth === 1) out.push(...pathLine(e, i, el))
      const chart = el.type === 'chart' && e.chartInfo(i, Number(el.id))
      if (chart) out.push(...chartLines(chart, depth + 1))
      if (el.children) walk(el.children, depth + 1)
    }
  }
  walk(elementsOf(e, i), 1)
  if (notes) out.push(`  notes: ${notes.replace(/\n/g, ' / ')}`)
  return out
}

/** Each section and the slides it has. */
function sectionLines(e: SlidesEngine): string[] {
  let start = 0
  return e.sections.map(({ name, count }, i) => {
    const from = start + 1
    start += count
    return `  ${i + 1}. “${name}”: ${count === 0 ? 'no slides' : count === 1 ? `slide ${from}` : `slides ${from} to ${start}`}`
  })
}

export function readSlides(e: SlidesEngine, args: Args): string {
  const one = args.slide === undefined ? undefined : placeIndex(e, args.slide)
  if (one !== undefined && one >= DESIGNS) return slideLines(e, one).join('\n')
  const out = [
    `${plural(e.slides.length, 'slide')}, each ${r(e.width)} × ${r(e.height)} pixels (96 to an inch). ${designLine(e)}`,
    'Shapes are listed back to front: a later one covers an earlier one where they overlap. view_document shows a slide as a picture.',
  ]
  const sections = sectionLines(e)
  if (sections.length) out.push('', 'Sections:', ...sections)
  e.slides.forEach((_, i) => {
    if (one !== undefined && one !== i) return
    out.push('', ...slideLines(e, i))
  })
  return out.join('\n')
}

/** find_text in a presentation: each shape or slide's notes with a match. */
export function findInSlides(e: SlidesEngine, find: string, matchCase: boolean): string {
  let total = 0
  const places: string[] = []
  const add = (where: string, text: string) => {
    const hit = found(text, find, matchCase)
    if (!hit) return
    total += hit.count
    places.push(`- ${where}${hit.count > 1 ? ` (${hit.count} times)` : ''}: ${hit.around}`)
  }
  e.slides.forEach((s, i) => {
    const walk = (els: Element[]) => {
      for (const el of els) {
        if (el.text) add(`slide ${i + 1}, shape "${el.id}" “${el.name}”`, el.text)
        if (el.children) walk(el.children)
      }
    }
    walk(elementsOf(e, i))
    if (s.notes) add(`slide ${i + 1}, notes`, s.notes)
  })
  return foundAnswer(find, places, total)
}

export function slideIndex(e: SlidesEngine, n: number | undefined): number {
  if (n === undefined || n < 1 || n > e.slides.length) throw new ToolError(`There’s no slide ${n ?? ''}; the presentation has ${e.slides.length} (1 to ${e.slides.length}).`)
  return n - 1
}

/** A shape on a slide, anywhere in its groups, and the group it's in. */
export function findShape(e: SlidesEngine, i: number, id: string): { el: Element; group: Element | null } {
  const walk = (els: Element[], group: Element | null): { el: Element; group: Element | null } | null => {
    for (const el of els) {
      if (el.id === id) return { el, group }
      const hit = el.children && walk(el.children, el)
      if (hit) return hit
    }
    return null
  }
  const hit = walk(elementsOf(e, i), null)
  if (!hit) throw new ToolError(`Slide ${i + 1} has no shape "${id}". read_document lists them.`)
  return hit
}

/** A shape that isn't inside a group: the ones that move, restack and get deleted on their own. */
function topShape(e: SlidesEngine, i: number, id: string, doing: string): Element {
  const { el, group } = findShape(e, i, id)
  if (group) throw new ToolError(`Shape "${id}" is inside group "${group.id}". To ${doing} it on its own, ungroup the group first (ungroup_shapes), or ${doing} the whole group.`)
  return el
}

const shapeIds = (args: Args): string[] => {
  const v = args.shapes
  const list = Array.isArray(v) ? v.map(String) : typeof v === 'string' ? v.split(',').map((s) => s.trim()) : []
  if (!list.length) throw new ToolError('Give shapes, a list of ids like ["4", "7"].')
  return list
}

/** What a shape overlaps, and whether it's off the slide: for the answer after moving it. */
function surroundings(e: SlidesEngine, i: number, el: Element): string {
  const notes: string[] = []
  const right = el.x + el.width
  const bottom = el.y + el.height
  if (el.x < -1 || el.y < -1 || right > e.width + 1 || bottom > e.height + 1) {
    const inside = el.x < e.width && right > 0 && el.y < e.height && bottom > 0
    notes.push(inside ? 'It runs off the edge of the slide.' : 'It’s off the slide, so it won’t show.')
  }
  const covers: string[] = []
  for (const other of elementsOf(e, i)) {
    if (other.id === el.id) continue
    const w = Math.min(right, other.x + other.width) - Math.max(el.x, other.x)
    const h = Math.min(bottom, other.y + other.height) - Math.max(el.y, other.y)
    // A shape that covers most of the slide is a background, which everything overlaps.
    if (w > 2 && h > 2 && other.width * other.height < e.width * e.height * 0.8) covers.push(`"${other.id}" “${other.name}”`)
  }
  if (covers.length) notes.push(`It overlaps ${covers.join(', ')}.`)
  return notes.length ? `\n${notes.join(' ')}` : ''
}

/** The answer after a change to a shape: the shape as it is once everyone has the change. */
const afterShape = (e: SlidesEngine, i: number, id: string, surround = false) => () => {
  if (i >= e.slides.length) return ''
  const hit = findHit(e, i, id)
  if (!hit) return `\nShape "${id}" isn’t on ${placeName(e, i)} any more; someone else changed it. Read the slide again.`
  const order = elementsOf(e, i).map((el) => el.id)
  const at = order.indexOf(id)
  const layer = surround && at >= 0 ? `\nIt’s ${at + 1} of ${order.length} from the back.` : ''
  return `\nSlide ${i + 1}, now:\n${[shapeLine(hit), ...pathLine(e, i, hit)].join('\n')}${surround ? surroundings(e, i, hit) : ''}${layer}`
}

function findHit(e: SlidesEngine, i: number, id: string): Element | null {
  try {
    return findShape(e, i, id).el
  } catch {
    return null
  }
}

// ── Seeing

/** A slide as a picture, each shape outlined with its id; or just one shape, closer up. */
/** `type` is the picture's: JPEG for agents, PNG for `writan render`, which can make it up to `widest` pixels wide. */
export async function viewSlide(e: SlidesEngine, args: Args, type: 'image/jpeg' | 'image/png' = 'image/jpeg', widest = 2000): Promise<Answer> {
  const i = placeIndex(e, args.slide)
  const labels = args.labels !== false
  const els = elementsOf(e, i)
  const marks: Mark[] = []
  const walk = (list: Element[]) => {
    for (const el of list) {
      marks.push({ label: el.id, x: el.x, y: el.y, w: el.width, h: el.height, rot: el.rotation })
      if (el.children) walk(el.children)
    }
  }
  if (labels) walk(els)
  const id = str(args, 'shape')
  let view: { x: number; y: number; w: number; h: number } | undefined
  if (id) {
    const el = findShape(e, i, id).el
    const pad = 12
    view = { x: Math.max(0, el.x - pad), y: Math.max(0, el.y - pad), w: Math.min(e.width, el.x + el.width + pad) - Math.max(0, el.x - pad), h: Math.min(e.height, el.y + el.height + pad) - Math.max(0, el.y - pad) }
    if (view.w < 4 || view.h < 4) throw new ToolError(`Shape "${id}" is off the slide, so there’s nothing to show.`)
  }
  const want = Math.min(widest, Math.max(200, num(args, 'width') ?? 1280))
  // A small shape close up is drawn at most three times its size, unless a width asks for more.
  const scale = Math.min(want / (view?.w ?? e.width), view && num(args, 'width') === undefined ? 3 : Infinity)
  await e.outlined()
  const items = await whileOpen(e, e.withFonts(() => e.paintItems(i)))
  const canvas = await draw({ width: e.width, height: e.height, items, styles: e.styles, media: e.media }, scale, marks, view)
  const { width: w, height: h } = canvas
  const picture = await canvasPicture(canvas, type)
  const text = [
    `${placeName(e, i).replace(/^./, (c) => c.toUpperCase())}${id ? `, shape "${id}"` : ''}, ${w} × ${h} (the slide is ${r(e.width)} × ${r(e.height)} pixels).${labels ? ' Each shape is outlined in pink with its id.' : ''}`,
    ...slideLines(e, i).slice(1),
  ].join('\n')
  return { text, pictures: [picture] }
}

// ── Editing

/** Types `text` into a shape on the active slide, replacing what's there. */
function typeInto(e: SlidesEngine, id: string, text: string) {
  e.run({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
  if (e.state.editing !== id) throw new ToolError(`Shape "${id}" doesn’t hold text.`)
  e.run({ cmd: 'selectAllText' })
  typeLines(e, text)
}

function typeLines(e: SlidesEngine, text: string) {
  text
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .forEach((line, i) => {
      if (i) e.run({ cmd: 'enter' })
      if (line) e.run({ cmd: 'insertText', text: line })
      // An empty shape needs the selection gone before the first line.
      else if (i === 0) e.run({ cmd: 'deleteText', word: false })
    })
}

interface TextPatch {
  fontFamily?: string
  fontSize?: number
  bold?: boolean
  italic?: boolean
  underline?: boolean
  strikethrough?: boolean
  color?: string
  align?: string
}

function textPatch(args: Args): TextPatch {
  const p: TextPatch = {}
  const font = str(args, 'font')
  if (font) p.fontFamily = font
  const size = num(args, 'size')
  if (size !== undefined) {
    if (size < 1 || size > 400) throw new ToolError('Give a font size in points, from 1 to 400.')
    p.fontSize = size
  }
  for (const k of ['bold', 'italic', 'underline', 'strikethrough'] as const) {
    const v = bool(args, k)
    if (v !== undefined) p[k] = v
  }
  const color = str(args, 'color')
  if (color) p.color = `#${hexColor(color, 'The color')}`
  const align = str(args, 'align')
  if (align) {
    if (!['left', 'center', 'right', 'justify'].includes(align)) throw new ToolError('align is left, center, right or justify.')
    p.align = align
  }
  return p
}

const SHAPES: Record<string, string> = {
  rectangle: 'rect',
  square: 'rect',
  'rounded rectangle': 'roundRect',
  oval: 'ellipse',
  circle: 'ellipse',
  star: 'star5',
  arrow: 'rightArrow',
}

/** The preset an agent means, by DrawingML's name for it, Office's, or a plain word. */
function presetOf(e: SlidesEngine, kind: string): string {
  const same = (name: string) => name.toLowerCase() === kind.trim().toLowerCase()
  const found =
    Object.entries(SHAPES).find(([word]) => same(word))?.[1] ??
    Object.keys(JSON.parse(e.doc.shapeOutlines(9, 9))).find(same) ??
    SHAPE_GROUPS.flatMap((g) => g.shapes).find((s) => same(s.label))?.preset
  if (!found) throw new ToolError(`Writan has no shape “${kind}”. Give ${KIND}`)
  return found
}

/** Width and height the agent gave, checked before anything changes. A line can be 0 one way. */
function checkSize(args: Args) {
  for (const k of ['width', 'height']) {
    const v = num(args, k)
    if (v !== undefined && v < 1) throw new ToolError('Width and height must be at least 1 pixel.')
  }
}

/** Where a new or moved shape goes: what's given, the rest from `from`, keeping proportions when one side is given. */
function boxFrom(args: Args, from: { x: number; y: number; width: number; height: number }, keep = true) {
  const w0 = num(args, 'width')
  const h0 = num(args, 'height')
  let w = w0 ?? from.width
  let h = h0 ?? from.height
  if (keep && from.width > 0 && from.height > 0) {
    if (w0 !== undefined && h0 === undefined) h = (from.height * w0) / from.width
    if (h0 !== undefined && w0 === undefined) w = (from.width * h0) / from.height
  }
  return { x: num(args, 'x') ?? from.x, y: num(args, 'y') ?? from.y, w, h }
}

/** Shows the agent on the shapes it changed, without leaving it typing in one. */
function pick(e: SlidesEngine, ids: string[]) {
  if (e.state.editing) e.run({ cmd: 'endEdit' })
  e.run({ cmd: 'selectFrames', ids: ids.map(Number) })
}

/** Selects text in a shape (on the active slide) from (paragraph, offset) to (paragraph, offset), offsets in UTF-16 units. */
function selectIn(e: SlidesEngine, id: string, a: [number[], number], f: [number[], number]) {
  if (!e.run<boolean>({ cmd: 'selectText', id: Number(id), anchor: a, focus: f })) throw new ToolError(`Shape "${id}" doesn’t hold text.`)
}

interface ParaText {
  frame: string
  path: number[]
  text: string
}

const textsOf = (e: SlidesEngine, id: string) => (JSON.parse(e.doc.slideText()) as ParaText[]).filter((t) => t.frame === id)

function formatText(e: SlidesEngine, args: Args): Answer {
  const wordOnly = ['style', 'highlight', 'list', 'line_spacing'].filter((k) => args[k] !== undefined)
  if (wordOnly.length) throw new ToolError(`${wordOnly.join(', ')} ${wordOnly.length === 1 ? 'is' : 'are'} for Word documents. In a presentation, format_text sets font, size, bold, italic, underline, strikethrough, color and align.`)
  const i = placeIndex(e, args.slide)
  const id = need(str(args, 'shape'), 'the shape')
  e.run({ cmd: 'setActive', index: i })
  const el = topShape(e, i, id, 'format')
  const patch = textPatch(args)
  if (!Object.keys(patch).length) throw new ToolError('Give what to change: font, size, bold, italic, underline, strikethrough, color or align.')
  const from = int(args, 'from')
  const to = int(args, 'to')
  const find = str(args, 'find')
  const isTable = el.type === 'table'
  if (from === undefined && to === undefined && !find) {
    // All its text, as the inspector does with the shape picked.
    pick(e, [id])
    e.run({ cmd: isTable ? 'tableTextStyle' : 'textStyle', patch })
    return { text: 'Formatted.', after: afterShape(e, i, id) }
  }
  const paras = textsOf(e, id)
  if (!paras.length) throw new ToolError(`Shape "${id}" doesn’t hold text.`)
  const a = from ?? 1
  const b = to ?? (from !== undefined ? from : paras.length)
  if (a < 1 || b > paras.length || a > b) throw new ToolError(`Shape "${id}" has ${plural(paras.length, 'paragraph')} (1 to ${paras.length}).`)
  let count = 0
  grouped(e, () => {
    if (find) {
      for (let p = a - 1; p < b; p++) {
        const t = paras[p].text
        const low = t.toLowerCase()
        const q = find.toLowerCase()
        for (let at = low.indexOf(q); at >= 0 && q; at = low.indexOf(q, at + q.length)) {
          selectIn(e, id, [paras[p].path, at], [paras[p].path, at + q.length])
          e.run({ cmd: 'textStyle', patch })
          count++
        }
      }
    } else {
      selectIn(e, id, [paras[a - 1].path, 0], [paras[b - 1].path, paras[b - 1].text.length])
      e.run({ cmd: 'textStyle', patch })
      count = 1
    }
    pick(e, [id])
  })
  if (find && !count) throw new ToolError(`“${find}” isn’t in ${a === 1 && b === paras.length ? `shape "${id}"` : `those paragraphs of shape "${id}"`}.`)
  return { text: find ? `Formatted ${plural(count, 'match', 'matches')}.` : `Formatted ${a === b ? `paragraph ${a}` : `paragraphs ${a}–${b}`}.`, after: afterShape(e, i, id) }
}

async function cropPicture(e: SlidesEngine, args: Args): Promise<Answer> {
  let i = placeIndex(e, args.slide)
  const id = need(str(args, 'shape'), 'the shape')
  e.run({ cmd: 'setActive', index: i })
  const el = topShape(e, i, id, 'crop')
  if (el.type !== 'image' || !el.media) throw new ToolError(`Shape "${id}" isn’t a picture.`)
  const fit = str(args, 'fit')
  const [l0, t0, r0, b0] = el.crop ?? [0, 0, 0, 0]
  const { x, y, width: w, height: h } = el
  let crop: [number, number, number, number]
  let to = { x, y, w, h }
  if (fit === 'fill' || fit === 'fit') {
    const size = await whileOpen(e, naturalSize(e.media, el.media))
    if (!size) throw new ToolError('Writan can’t read that picture’s size, so it can’t fit it. Give left, top, right and bottom instead.')
    // Another call may have made another slide active meanwhile, or someone changed this one.
    i = placeIndex(e, args.slide)
    e.run({ cmd: 'setActive', index: i })
    const now = topShape(e, i, id, 'crop')
    if (now.media !== el.media || now.x !== x || now.y !== y || now.width !== w || now.height !== h) throw new ToolError('Someone changed that picture meanwhile. Read the slide again.')
    const A = size.width / size.height
    const F = w / h
    if (fit === 'fill') {
      const keep = str(args, 'keep') ?? 'center'
      if (A > F) {
        const cut = 1 - F / A
        const l = keep === 'left' ? 0 : keep === 'right' ? cut : cut / 2
        crop = [l, 0, cut - l, 0]
      } else {
        const cut = 1 - A / F
        const t = keep === 'top' ? 0 : keep === 'bottom' ? cut : cut / 2
        crop = [0, t, 0, cut - t]
      }
    } else {
      crop = [0, 0, 0, 0]
      to = A > F ? { x, y: y + (h - w / A) / 2, w, h: w / A } : { x: x + (w - h * A) / 2, y, w: h * A, h }
    }
  } else {
    if (fit) throw new ToolError('fit is "fill" or "fit".')
    const side = (k: string, now: number) => {
      const v = num(args, k)
      if (v === undefined) return now
      if (v < 0 || v >= 1) throw new ToolError(`${k} is a share of the picture, from 0 to under 1, like 0.1.`)
      return v
    }
    crop = [side('left', l0), side('top', t0), side('right', r0), side('bottom', b0)]
    if (crop[0] + crop[2] > 0.98 || crop[1] + crop[3] > 0.98) throw new ToolError('That would cut away the whole picture.')
    // The picture stays where it is and the same size; the frame shows a different part of it.
    const iw = w / Math.max(0.01, 1 - l0 - r0)
    const ih = h / Math.max(0.01, 1 - t0 - b0)
    const ix = x - l0 * iw
    const iy = y - t0 * ih
    to = { x: ix + crop[0] * iw, y: iy + crop[1] * ih, w: iw * (1 - crop[0] - crop[2]), h: ih * (1 - crop[1] - crop[3]) }
  }
  e.run({ cmd: 'crop', id: Number(id), left: crop[0], top: crop[1], right: crop[2], bottom: crop[3], ...to })
  pick(e, [id])
  return { text: 'Cropped.', after: afterShape(e, i, id, true) }
}

/** edit_shape's moving, resizing, turning, flipping and restacking, checked; null if there's none. */
function planMove(e: SlidesEngine, id: string, el: Element, args: Args): (() => void) | null {
  const fh = bool(args, 'flip_horizontal')
  const fv = bool(args, 'flip_vertical')
  const layer = str(args, 'layer')
  if (!['x', 'y', 'width', 'height', 'rotation'].some((k) => num(args, k) !== undefined) && fh === undefined && fv === undefined && layer === undefined) return null
  checkSize(args)
  const b = boxFrom(args, el, args.keep_proportions !== false)
  const rot = num(args, 'rotation') ?? el.rotation
  if (layer && !['front', 'forward', 'backward', 'back'].includes(layer)) throw new ToolError('layer is front, forward, backward or back.')
  return () => {
    // Moving alone keeps the size as it is: a line's box has no height, which a new box can't have.
    if (b.w === el.width && b.h === el.height && rot === el.rotation) {
      if (b.x !== el.x || b.y !== el.y) e.run({ cmd: 'moveFrames', ids: [Number(id)], dx: b.x - el.x, dy: b.y - el.y })
    } else e.run({ cmd: 'setBox', id: Number(id), x: b.x, y: b.y, w: b.w, h: b.h, rot })
    pick(e, [id])
    if (fh !== undefined && fh !== el.flipHorizontal) e.run({ cmd: 'flip', horizontal: true })
    if (fv !== undefined && fv !== el.flipVertical) e.run({ cmd: 'flip', horizontal: false })
    if (layer) e.run({ cmd: 'restack', how: layer })
  }
}

/** edit_shape's other shape and adjustments, checked; null if there's none. */
function planShape(e: SlidesEngine, id: string, el: Element, args: Args): (() => void) | null {
  const kind = str(args, 'kind')
  const adjust = Object.entries((args.adjust ?? {}) as Record<string, unknown>)
  const path = pathArg(args)
  if (path) {
    if (kind !== undefined || adjust.length) throw new ToolError('Give either path, or kind and adjust.')
    if (!e.shapePoints(id) || el.mathTag) throw new ToolError(`Shape "${id}" can’t have an outline of its own.`)
    return () => {
      const { box } = e.shapePoints(id)!
      const lines = path.map((l) => mapped(l, (p) => intoBox(box, p)))
      if (!e.run<boolean>({ cmd: 'points', id: Number(id), shape: [{ lines }] })) throw new ToolError('That path isn’t a shape.')
    }
  }
  if (kind === undefined && !adjust.length) return null
  if (!['shape', 'text', 'connector', 'image'].includes(el.type)) throw new ToolError(`Shape "${id}" can’t be another shape.`)
  const preset = kind === undefined ? undefined : presetOf(e, kind)
  const isLine = (name: string) => name === 'line' || /^(straight|bent|curved)Connector/.test(name)
  if (preset && isLine(preset) !== (el.type === 'connector')) throw new ToolError(el.type === 'connector' ? 'A line can only become another line.' : 'Only a line can become a line.')
  if (adjust.some(([, v]) => typeof v !== 'number')) throw new ToolError('adjust gives each adjustment a number, like {"adj1": 30000}.')
  const has = JSON.parse(e.doc.adjustments(Number(id), preset)) as [string, number][]
  const wrong = adjust.find(([name]) => !has.some(([n]) => n === name))
  if (wrong) throw new ToolError(has.length ? `There’s no adjustment “${wrong[0]}”. This shape has ${has.map(([name, value]) => `${name} (${Math.round(value)})`).join(', ')}.` : 'This shape has nothing to adjust.')
  return () => {
    pick(e, [id])
    if (preset) e.run({ cmd: 'changeShape', preset })
    if (adjust.length) e.run({ cmd: 'adjust', id: Number(id), values: adjust })
  }
}

/** Runs `patch` on a shape, or says it can't. */
function dress(e: SlidesEngine, id: string, patch: LooksPatch) {
  pick(e, [id])
  if (!e.run<boolean>({ cmd: 'looks', patch })) throw new ToolError(`Shape "${id}" can’t look like that.`)
}

/** Adds a picture an agent gave to the presentation, to fill something with, and gives its media id. */
const pictureFor = (e: SlidesEngine, local: boolean) => async (from: Args) => {
  const { bytes } = await whileOpen(e, pictureBytes(from, local))
  const type = pictureType(bytes)
  if (!type) throw new ToolError('That isn’t a picture Writan can put on a slide.')
  const pic = await whileOpen(e, scaledPicture(bytes, type, e.width * 2, e.height * 2))
  return e.doc.addPicture(pic.bytes, pic.type)
}

/** The background an agent asked for: a fill, null for what it would have, or nothing. */
async function backgroundArg(e: SlidesEngine, args: Args, local: boolean): Promise<FillLook | null | undefined> {
  const fill = await fillArg(args, 'background', pictureFor(e, local))
  return fill?.kind === 'none' ? null : fill
}

const PLACES: Record<string, string> = { 'next slide': 'nextslide', 'previous slide': 'previousslide', 'first slide': 'firstslide', 'last slide': 'lastslide', 'last slide shown': 'lastslideviewed', 'end show': 'endshow' }

/** What `link` means besides a web address: a place in the show, or a slide's index. */
function placeOf(e: SlidesEngine, link: string): { place?: string; slide?: number } | null {
  const to = link.trim().toLowerCase()
  if (Object.hasOwn(PLACES, to)) return { place: PLACES[to] }
  const n = /^slide (\d+)$/.exec(to)
  return n && { slide: slideIndex(e, Number(n[1])) }
}

function setClick(e: SlidesEngine, id: string, link: string) {
  const to = placeOf(e, link)
  if (to) {
    if (!e.run<boolean>({ cmd: 'jump', id: Number(id), place: to.place ?? null, slide: to.slide ?? null })) throw new ToolError('Something on a layout or master can’t link to one slide. Put it on the slides instead.')
  } else e.run({ cmd: 'link', id: Number(id), url: link.trim() || null })
}

/** edit_shape: everything given, checked before anything changes, as one change. */
async function editShape(e: SlidesEngine, args: Args, local: boolean): Promise<Answer> {
  // A picture may take a while to load, and the slide could change meanwhile.
  const looks = await looksArg(args, pictureFor(e, local))
  const i = placeIndex(e, args.slide)
  const id = need(str(args, 'shape'), 'the shape')
  e.run({ cmd: 'setActive', index: i })
  const el = topShape(e, i, id, 'change')
  const move = planMove(e, id, el, args)
  const link = str(args, 'link')
  if (looks && !['shape', 'text', 'connector', 'image', 'group'].includes(el.type)) throw new ToolError(`Shape "${id}" has no fill, outline or effects of its own.`)
  if (link !== undefined && placeOf(e, link) && !['shape', 'text', 'connector', 'image'].includes(el.type)) throw new ToolError(`Shape "${id}" can only link to a web address.`)
  const like = str(args, 'like')
  if (like) topShape(e, i, like, 'copy the look of')
  if (like) pick(e, [like])
  const look = like && e.copyFormat()
  if (like && !look) throw new ToolError(`Shape "${like}" has no look to copy.`)
  const alt = altArg(args, el.alt)
  const shapes = planShape(e, id, el, args)
  if (!move && !looks && link === undefined && !like && !alt && !shapes) throw new ToolError('Give what to change: kind, adjust, path, x, y, width, height, rotation, flip_horizontal, flip_vertical, layer, like, fill, outline, outline_width, outline_dash, arrowheads, effects, solid, link, alt_text or decorative.')
  grouped(e, () => {
    move?.()
    if (look) {
      pick(e, [id])
      e.paintFormat(look, false)
    }
    shapes?.()
    if (looks) dress(e, id, looks)
    if (link !== undefined) setClick(e, id, link)
    if (alt) e.run({ cmd: 'altText', id: Number(id), alt })
  })
  return { text: move ? 'Moved.' : 'Formatted.', after: afterShape(e, i, id, true) }
}

async function addShape(e: SlidesEngine, args: Args, local: boolean): Promise<Answer> {
  placeIndex(e, args.slide)
  const kind = need(str(args, 'kind'), 'the kind').trim().toLowerCase()
  const path = pathArg(args)
  if (!!path !== (kind === 'freeform')) throw new ToolError(path ? 'Only a freeform has a path.' : 'Give the freeform’s path.')
  const made = path || ['text box', 'textbox', 'text', 'table'].includes(kind) ? null : presetOf(e, kind)
  const text = str(args, 'text')
  const patch = textPatch(args)
  checkSize(args)
  const looks = await looksArg(args, pictureFor(e, local))
  if (looks && kind === 'table') throw new ToolError('A table has no fill, outline or effects of its own.')
  // The slide is found once a picture has loaded.
  const i = placeIndex(e, args.slide)
  e.run({ cmd: 'setActive', index: i })
  const id = grouped(e, () => {
    let id: string
    if (kind === 'text box' || kind === 'textbox' || kind === 'text') id = e.run<string>({ cmd: 'insertTextBox' })
    else if (kind === 'table') {
      const rows = int(args, 'rows') ?? 2
      const cols = int(args, 'columns') ?? 2
      if (rows < 1 || rows > 50 || cols < 1 || cols > 20) throw new ToolError('A table has 1 to 50 rows and 1 to 20 columns.')
      id = e.run<string>({ cmd: 'insertTable', rows, cols })
    } else if (path) {
      id = e.run<string>({ cmd: 'insertFreeform', shape: [{ lines: path }] })
      if (id === '0') throw new ToolError('That path isn’t a shape.')
    } else {
      id = e.run<string>({ cmd: 'insertShape', preset: made })
    }
    const el = findShape(e, i, id).el
    const b = boxFrom(args, el, false)
    if (num(args, 'x') !== undefined || num(args, 'y') !== undefined || num(args, 'width') !== undefined || num(args, 'height') !== undefined) {
      // A size without a place keeps it in the middle.
      const x = num(args, 'x') ?? (e.width - b.w) / 2
      const y = num(args, 'y') ?? (e.height - b.h) / 2
      e.run({ cmd: 'setBox', id: Number(id), x, y, w: b.w, h: b.h, rot: 0 })
    }
    if (text && el.type !== 'table' && el.type !== 'connector') typeInto(e, id, text)
    pick(e, [id])
    if (Object.keys(patch).length) e.run({ cmd: kind === 'table' ? 'tableTextStyle' : 'textStyle', patch })
    if (looks) dress(e, id, looks)
    return id
  })
  return { text: `Added shape "${id}" on ${placeName(e, i)}.`, after: afterShape(e, i, id, true) }
}

async function addPicture(e: SlidesEngine, args: Args, local: boolean): Promise<Answer> {
  placeIndex(e, args.slide)
  checkSize(args)
  const got = await whileOpen(e, pictureBytes(args, local))
  const type = pictureType(got.bytes)
  if (!type) throw new ToolError('That isn’t a picture Writan can put on a slide.')
  const pic = await whileOpen(e, scaledPicture(got.bytes, type, e.width * 2, e.height * 2))
  // The slide is found once the picture has loaded, as when any edit starts.
  const i = placeIndex(e, args.slide)
  e.run({ cmd: 'setActive', index: i })
  const alt = altArg(args, { text: '', decorative: false })
  const id = grouped(e, () => {
    const id = e.doc.insertImage(pic.bytes, pic.type, pic.width, pic.height, str(args, 'name') ?? got.name)
    e.refresh()
    const el = findShape(e, i, id).el
    if (['x', 'y', 'width', 'height'].some((k) => num(args, k) !== undefined)) {
      const b = boxFrom(args, el, true)
      const x = num(args, 'x') ?? (e.width - b.w) / 2
      const y = num(args, 'y') ?? (e.height - b.h) / 2
      e.run({ cmd: 'setBox', id: Number(id), x, y, w: b.w, h: b.h, rot: 0 })
    }
    if (alt) e.run({ cmd: 'altText', id: Number(id), alt })
    pick(e, [id])
    return id
  })
  return { text: `Added picture "${id}" on ${placeName(e, i)}.`, after: afterShape(e, i, id, true) }
}

function setTableText(e: SlidesEngine, args: Args): Answer {
  const i = placeIndex(e, args.slide)
  const id = need(str(args, 'shape'), 'the shape')
  e.run({ cmd: 'setActive', index: i })
  const el = topShape(e, i, id, 'write in')
  if (el.type !== 'table' || !el.table) throw new ToolError(`Shape "${id}" isn’t a table.`)
  const cells = args.cells
  if (!Array.isArray(cells) || !cells.every((row) => Array.isArray(row))) throw new ToolError('Give cells as a list of rows, like [["Dish", "Price"], ["Pad thai", "$12"]].')
  const r0 = (int(args, 'row') ?? 1) - 1
  const c0 = (int(args, 'column') ?? 1) - 1
  if (r0 < 0 || c0 < 0) throw new ToolError('row and column count from 1.')
  const rows = r0 + cells.length
  const cols = c0 + Math.max(0, ...cells.map((row: unknown[]) => row.length))
  if (rows > 50 || cols > 20) throw new ToolError('A table has at most 50 rows and 20 columns.')
  grouped(e, () => {
    pick(e, [id])
    if (rows > el.table!.rows) e.run({ cmd: 'table', op: 'rows', value: String(rows) })
    if (cols > el.table!.columns) e.run({ cmd: 'table', op: 'cols', value: String(cols) })
    cells.forEach((row: unknown[], ri: number) =>
      row.forEach((v, ci) => {
        const r = r0 + ri
        const c = c0 + ci
        const paras = textsOf(e, id).filter((t) => t.path.length >= 4 && t.path[t.path.length - 3] === r && t.path[t.path.length - 2] === c)
        if (!paras.length) return
        const last = paras[paras.length - 1]
        selectIn(e, id, [paras[0].path, 0], [last.path, last.text.length])
        const text = String(v ?? '')
        if (paras.length > 1 || paras[0].text) e.run({ cmd: 'deleteText', word: false })
        typeLines(e, text || '')
      }),
    )
    pick(e, [id])
  })
  return {
    text: `Wrote ${plural(cells.reduce((n: number, row: unknown[]) => n + row.length, 0), 'cell')}.`,
    after: afterShape(e, i, id),
  }
}

function editSection(e: SlidesEngine, args: Args): Answer {
  const [before, n, name, to, remove] = [int(args, 'before'), int(args, 'section'), str(args, 'name')?.trim(), int(args, 'to'), str(args, 'remove')]
  const after = () => (e.sections.length ? `\nSections now:\n${sectionLines(e).join('\n')}` : '\nThere are no sections now.')
  if (before !== undefined) {
    if (n !== undefined || to !== undefined || remove !== undefined) throw new ToolError('To add a section, give only before and name.')
    e.run({ cmd: 'addSection', index: slideIndex(e, before), name: name || null })
    return { text: 'Added.', after }
  }
  const section = n === undefined ? undefined : e.sections[n - 1]
  if (!section) throw new ToolError(n === undefined ? 'Give section, or before to add one.' : `There’s no section ${n}; the presentation has ${e.sections.length}.`)
  if (remove !== undefined) {
    if (name || to !== undefined) throw new ToolError('Leave out name and to when removing a section.')
    if (remove !== 'section' && remove !== 'section and slides') throw new ToolError('remove is "section" or "section and slides".')
    e.run({ cmd: 'removeSection', id: section.id, slides: remove !== 'section' })
    return { text: 'Removed.', after }
  }
  if (!name && to === undefined) throw new ToolError('Give name, to or remove.')
  if (to !== undefined && (to < 1 || to > e.sections.length)) throw new ToolError(`to is from 1 to ${e.sections.length}.`)
  grouped(e, () => {
    if (name) e.run({ cmd: 'renameSection', id: section.id, name })
    if (to !== undefined) e.run({ cmd: 'moveSection', id: section.id, to: to - 1 })
  })
  return { text: 'Done.', after }
}

function setFooters(e: SlidesEngine, args: Args): Answer {
  const one = int(args, 'slide')
  const only = one === undefined ? null : slideIndex(e, one)
  const [number, date, footer] = [bool(args, 'number'), str(args, 'date'), str(args, 'footer')]
  const [titles, first] = [bool(args, 'on_title_slides'), int(args, 'first_number')]
  if ([number, date, footer, titles, first].every((v) => v === undefined)) throw new ToolError('Give what to change: number, date, footer, on_title_slides or first_number.')
  if (first !== undefined && (first < 0 || first > 9999)) throw new ToolError('first_number is from 0 to 9999.')
  const lang = 'en-US'
  const today = date?.trim().toLowerCase() === 'today'
  const show: Partial<Footers> = {
    ...(number !== undefined && { number }),
    ...(date !== undefined && { date: !date ? null : today ? { format: 'datetime1', text: dateField('datetime1', lang) ?? '', lang } : { format: null, text: date } }),
    ...(footer !== undefined && { footer: footer || null }),
  }
  grouped(e, () => {
    if (titles !== undefined) e.run({ cmd: 'footersOnTitles', on: titles })
    if (first !== undefined) e.run({ cmd: 'firstNumber', number: first })
    const indexes = only !== null ? [only] : e.slides.flatMap((s, i) => (s.title && !e.footersOnTitles ? [] : [i]))
    if (Object.keys(show).length) e.run({ cmd: 'footers', indexes, show })
  })
  return { text: 'Done.', after: () => (only !== null && only < e.slides.length ? `\n${slideLines(e, only).join('\n')}` : '') }
}

function setSlideSize(e: SlidesEngine, args: Args): Answer {
  const side = (k: string) => {
    const v = num(args, k)
    if (v === undefined || v < 1 || v > 56) throw new ToolError(`Give ${k} in inches, from 1 to 56.`)
    return Math.round(v * 914_400)
  }
  const [width, height] = [side('width'), side('height')]
  const scale = str(args, 'scale') ?? 'fit'
  if (scale !== 'fit' && scale !== 'fill') throw new ToolError('scale is "fit" or "fill".')
  const changed = e.run<boolean>({ cmd: 'slideSize', width, height, fill: scale === 'fill' })
  return { text: changed ? 'Done.' : 'They’re that size already.', after: () => `\nSlides are ${r(e.width)} × ${r(e.height)} pixels now. Look at them with view_document, since what’s on them moved.` }
}

async function editLayout(e: SlidesEngine, args: Args, local: boolean): Promise<Answer> {
  const background = await backgroundArg(e, args, local)
  let i = placeIndex(e, need(str(args, 'layout'), 'the layout'))
  if (i < DESIGNS) throw new ToolError('Give a layout’s or master’s name, not a slide’s number.')
  const add = str(args, 'add')
  const name = str(args, 'name')
  const placeholder = str(args, 'placeholder')
  const to = int(args, 'to')
  if (bool(args, 'delete')) {
    const { master, slides } = e.designs[i - DESIGNS]
    const what = placeName(e, i)
    if (slides) throw new ToolError(`${plural(slides, 'slide')} ${slides === 1 ? 'is' : 'are'} on ${what}. Put ${slides === 1 ? 'it' : 'them'} on another first, with edit_slide.`)
    if (!e.run<boolean>({ cmd: master ? 'deleteMaster' : 'deleteLayout', index: i })) throw new ToolError(`${what} can’t be deleted: it’s the only one.`)
    return { text: `Deleted ${what}.` }
  }
  if ([add, name, background, placeholder, to].every((v) => v === undefined)) throw new ToolError('Give what to change: add, name, background, placeholder, to or delete.')
  if (add === 'master') await whileOpen(e, e.newMaster())
  const done = () => {
    if (add === 'master') i = e.state.active
    else if (add) {
      const { master } = e.designs[i - DESIGNS]
      e.run(add === 'copy' && master ? { cmd: 'copyMaster', index: i } : { cmd: 'addLayout', index: i, copy: add === 'copy' })
      i = e.state.active
    }
    const { master } = e.designs[i - DESIGNS]
    if (master && placeholder !== undefined) throw new ToolError('Only a layout takes a placeholder.')
    if (name) e.run({ cmd: 'renameDesign', index: i, name })
    if (background !== undefined) e.run({ cmd: 'background', indexes: [i], fill: background })
    if (placeholder) {
      e.run({ cmd: 'setActive', index: i })
      if (e.run({ cmd: 'insertPlaceholder', kind: placeholder }) == null) throw new ToolError(placeholder === 'title' ? 'It has a title already.' : `There’s no placeholder “${placeholder}”.`)
    }
    if (to !== undefined) {
      const id = e.designs[i - DESIGNS].id
      e.run({ cmd: master ? 'moveMaster' : 'moveLayout', index: i, to: Math.max(0, to - 1) })
      i = e.designs.find((d) => d.id === id)?.index ?? i
    }
  }
  grouped(e, done)
  return { text: 'Done.', after: () => (e.designs[i - DESIGNS] ? `\n${slideLines(e, i).join('\n')}` : '') }
}

const SLOTS = ['dk1', 'lt1', 'dk2', 'lt2', 'accent1', 'accent2', 'accent3', 'accent4', 'accent5', 'accent6', 'hlink', 'folHlink']

function editTheme(e: SlidesEngine, args: Args): Answer {
  e.run({ cmd: 'loadDesigns' })
  const master = str(args, 'master')
  const index = master ? placeIndex(e, master) : (e.designs.find((d) => d.master)?.index ?? 0)
  const colors = Object.entries((args.colors ?? {}) as Record<string, unknown>).map(([slot, hex]) => {
    if (!SLOTS.includes(slot)) throw new ToolError(`There’s no color “${slot}”. They are ${SLOTS.join(', ')}.`)
    return { slot, hex: hexColor(String(hex), slot) }
  })
  const fonts = [['heading', str(args, 'heading_font')], ['body', str(args, 'body_font')]].filter(([, name]) => name)
  if (!colors.length && !fonts.length) throw new ToolError('Give what to change: colors, heading_font or body_font.')
  grouped(e, () => {
    for (const c of colors) e.run({ cmd: 'themeColor', index, ...c })
    for (const [which, name] of fonts) e.run({ cmd: 'themeFont', index, which, name })
  })
  return { text: 'Done.', after: () => `\n${designLine(e)}` }
}

/** Runs a PowerPoint tool; `local` says whether the agent is on this computer. */
export async function slidesTool(e: SlidesEngine, name: string, args: Args, local: boolean, author: string): Promise<Answer> {
  switch (name) {
    case 'set_shape_text': {
      const i = placeIndex(e, args.slide)
      const id = need(str(args, 'shape'), 'the shape')
      e.run({ cmd: 'setActive', index: i })
      topShape(e, i, id, 'write in')
      grouped(e, () => typeInto(e, id, need(str(args, 'text'), 'the text')))
      return { text: 'Done.', after: afterShape(e, i, id) }
    }
    case 'format_text':
      return formatText(e, args)
    case 'edit_shape':
      return editShape(e, args, local)
    case 'crop_picture':
      return cropPicture(e, args)
    case 'add_shape':
      return addShape(e, args, local)
    case 'edit_section':
      return editSection(e, args)
    case 'edit_layout':
      return editLayout(e, args, local)
    case 'edit_theme':
      return editTheme(e, args)
    case 'set_footers':
      return setFooters(e, args)
    case 'set_slide_size':
      return setSlideSize(e, args)
    case 'add_picture':
      return addPicture(e, args, local)
    case 'set_table_text':
      return setTableText(e, args)
    case 'delete_shapes': {
      const i = placeIndex(e, args.slide)
      const ids = shapeIds(args)
      e.run({ cmd: 'setActive', index: i })
      for (const id of ids) topShape(e, i, id, 'delete')
      pick(e, ids)
      e.run({ cmd: 'delete' })
      return { text: `Deleted ${plural(ids.length, 'shape')}.` }
    }
    case 'copy_shapes': {
      const i = placeIndex(e, args.slide)
      const ids = shapeIds(args)
      const to = args.to_slide === undefined ? i : placeIndex(e, args.to_slide)
      e.run({ cmd: 'setActive', index: i })
      for (const id of ids) topShape(e, i, id, 'copy')
      const made = grouped(e, () => {
        pick(e, ids)
        if (to === i) {
          e.run({ cmd: 'duplicate' })
          return [...e.state.frames]
        }
        const json = e.doc.copyFrames()
        e.run({ cmd: 'setActive', index: to })
        if (!e.run<boolean>({ cmd: 'pasteFrames', json })) throw new ToolError('Those shapes can’t be copied to another slide.')
        return [...e.state.frames]
      })
      return {
        text: `Copied to ${placeName(e, to)} as ${made.map((m) => `"${m}"`).join(', ')}.`,
        after: () => made.map((m) => afterShape(e, to, m, true)()).join(''),
      }
    }
    case 'group_shapes': {
      const i = placeIndex(e, args.slide)
      const ids = shapeIds(args)
      e.run({ cmd: 'setActive', index: i })
      for (const id of ids) topShape(e, i, id, 'group')
      if (ids.length < 2) throw new ToolError('Give at least two shapes to group.')
      pick(e, ids)
      e.run({ cmd: 'group' })
      const id = e.state.frames[0]
      return { text: `Grouped as shape "${id}".`, after: afterShape(e, i, id) }
    }
    case 'ungroup_shapes': {
      const i = placeIndex(e, args.slide)
      const id = need(str(args, 'group'), 'the group')
      e.run({ cmd: 'setActive', index: i })
      if (topShape(e, i, id, 'ungroup').type !== 'group') throw new ToolError(`Shape "${id}" isn’t a group.`)
      pick(e, [id])
      e.run({ cmd: 'ungroup' })
      const parts = [...e.state.frames]
      return { text: `Ungrouped into ${parts.map((m) => `"${m}"`).join(', ')}.`, after: () => parts.map((m) => afterShape(e, i, m)()).join('') }
    }
    case 'add_slide': {
      const copy = int(args, 'copy')
      if (copy !== undefined) {
        const given = ['after', 'layout', 'title', 'body'].filter((k) => args[k] !== undefined)
        if (given.length) throw new ToolError(`With copy, leave out ${given.join(', ')}: the copy goes after the slide it copies, as it is. Change it afterwards.`)
        const i = slideIndex(e, copy)
        e.run({ cmd: 'duplicateSlides', indexes: [i] })
        return { text: `Copied slide ${i + 1} as slide ${i + 2}.`, after: () => (i + 1 < e.slides.length ? `\n${slideLines(e, i + 1).join('\n')}` : '') }
      }
      const after = int(args, 'after') === undefined ? e.slides.length - 1 : int(args, 'after') === 0 ? -1 : slideIndex(e, int(args, 'after'))
      const layoutName = str(args, 'layout')
      const layout = layoutName ? e.layouts.find((l) => l.name.toLowerCase() === layoutName.toLowerCase()) : null
      if (layoutName && !layout) throw new ToolError(`No layout “${layoutName}”. Layouts: ${e.layouts.map((l) => l.name).join(', ')}.`)
      grouped(e, () => {
        e.run({ cmd: 'addSlide', after: Math.max(0, after), layout: layout?.path ?? null })
        // "After 0" puts it first: added after the first, then moved to the front.
        if (after < 0) e.run({ cmd: 'moveSlide', from: 1, to: 0 })
        const i = after + 1
        e.run({ cmd: 'setActive', index: i })
        const els = elementsOf(e, i)
        const title = els.find((el) => el.placeholder === 'title' || el.placeholder === 'ctrTitle')
        const body = els.find((el) => el.placeholder === 'body' || el.placeholder === 'subTitle' || el.placeholder === 'obj')
        const t = str(args, 'title')
        const b = str(args, 'body')
        // A layout without the placeholder (Blank) gets a text box for it instead: one like the
        // deck's own titles and text on that layout, or else a plain one.
        const like = (t && !title) || (b && !body) ? boxesLike(e, i) : null
        const copied = (from: Element | null | undefined, text: string) => {
          if (!like || !from) return false
          e.run({ cmd: 'setActive', index: like.slide })
          pick(e, [from.id])
          const json = e.doc.copyFrames()
          e.run({ cmd: 'setActive', index: i })
          if (!e.run<boolean>({ cmd: 'pasteFrames', json })) return false
          const id = e.state.frames[0]
          e.run({ cmd: 'setBox', id: Number(id), x: from.x, y: from.y, w: from.width, h: from.height, rot: 0 })
          typeInto(e, id, text)
          e.run({ cmd: 'endEdit' })
          return true
        }
        const box = (text: string, y: number, h: number, size: number) => {
          const id = e.run<string>({ cmd: 'insertTextBox' })
          e.run({ cmd: 'setBox', id: Number(id), x: e.width * 0.08, y: e.height * y, w: e.width * 0.84, h: e.height * h, rot: 0 })
          typeInto(e, id, text)
          e.run({ cmd: 'selectAllText' })
          e.run({ cmd: 'textStyle', patch: { fontSize: size } })
        }
        if (t) {
          if (title) typeInto(e, title.id, t)
          else if (!copied(like?.title, t)) box(t, 0.08, 0.16, 36)
        }
        if (b) {
          if (body) typeInto(e, body.id, b)
          else if (!copied(like?.body, b)) box(b, 0.3, 0.6, 20)
        }
        e.run({ cmd: 'endEdit' })
      })
      const n = after + 2
      return { text: `Added slide ${n}.`, after: () => (n <= e.slides.length ? `\n${slideLines(e, n - 1).join('\n')}` : '') }
    }
    case 'set_slide_chart':
      return setChart(e, args)
    case 'comment_slide':
      return commentSlide(e, slideIndex(e, int(args, 'slide')), args, author)
    case 'animate_slide':
      return animateSlide(e, slideIndex(e, int(args, 'slide')), args, local)
    case 'delete_slide': {
      const i = slideIndex(e, int(args, 'slide'))
      if (e.slides.length === 1) throw new ToolError('That’s the only slide; a presentation needs one.')
      e.run({ cmd: 'deleteSlides', indexes: [i] })
      return { text: `Deleted slide ${i + 1}. The slides after it moved up one.`, after: () => `\n${plural(e.slides.length, 'slide')} now.` }
    }
    case 'edit_slide': {
      const background = await backgroundArg(e, args, local)
      let i = slideIndex(e, int(args, 'slide'))
      const layoutName = str(args, 'layout')
      const hidden = bool(args, 'hidden')
      const notes = str(args, 'notes')
      const to = int(args, 'to') === undefined ? undefined : slideIndex(e, int(args, 'to'))
      if (layoutName === undefined && background === undefined && hidden === undefined && notes === undefined && to === undefined)
        throw new ToolError('Give what to change: layout, background, hidden, notes or to.')
      const layout = layoutName ? e.layouts.find((l) => l.name.toLowerCase() === layoutName.toLowerCase()) : null
      if (layoutName && !layout) throw new ToolError(`No layout “${layoutName}”. Layouts: ${e.layouts.map((l) => l.name).join(', ')}.`)
      grouped(e, () => {
        e.run({ cmd: 'setActive', index: i })
        if (layout) e.run({ cmd: 'applyLayout', layout: layout.path })
        if (background !== undefined) e.run({ cmd: 'background', indexes: [i], fill: background })
        if (hidden !== undefined && hidden !== e.slides[i].hidden) e.run({ cmd: 'toggleHidden', indexes: [i] })
        if (notes !== undefined) e.run({ cmd: 'notes', index: i, text: notes })
        if (to !== undefined && to !== i) {
          e.run({ cmd: 'moveSlide', from: i, to })
          i = to
        }
      })
      const moved = to !== undefined ? ` It’s slide ${i + 1} now.` : ''
      return { text: `Done.${moved}`, after: () => (i < e.slides.length ? `\n${slideLines(e, i).join('\n')}` : '') }
    }
  }
  throw new ToolError(`${name} isn’t for presentations.`)
}

// ── What changed, for wait_for_changes

export interface SlidesSnapshot {
  size: string
  sections: string
  design: string
  slides: { id: string; revision: number; shapes: Map<string, string>; order: string[]; notes: string; animations: string; comments: string }[]
}

export function snapshotSlides(e: SlidesEngine): SlidesSnapshot {
  return {
    size: `${r(e.width)} × ${r(e.height)}`,
    sections: sectionLines(e).join('\n'),
    design: designLine(e),
    slides: e.slides.map((s, i) => {
      const shapes = new Map<string, string>()
      const walk = (els: Element[]) => {
        for (const el of els) {
          shapes.set(el.id, shapeLine(el, 0).replace(/^- /, ''))
          if (el.children) walk(el.children)
        }
      }
      const els = elementsOf(e, i)
      walk(els)
      return { id: s.id, revision: s.revision, shapes, order: els.map((el) => el.id), notes: s.notes, animations: animationLines(e, i).join('\n'), comments: commentLines(s.comments).join('\n') }
    }),
  }
}

/** What's different between two snapshots, slide by slide and shape by shape. */
export function slidesChanges(a: SlidesSnapshot, b: SlidesSnapshot): string {
  const out: string[] = []
  const before = new Map(a.slides.map((s, i) => [s.id, { s, i }]))
  const after = new Set(b.slides.map((s) => s.id))
  for (const [id, { i }] of before) if (!after.has(id)) out.push(`Slide ${i + 1} (as it was numbered) was deleted.`)
  if (a.size !== b.size) out.push(`The slides are ${b.size} pixels now, ${a.size} before, and what’s on them was scaled.`)
  if (a.design !== b.design) out.push(`The layouts or themes changed. ${b.design}`)
  if (a.sections !== b.sections) out.push(b.sections ? `The sections are now:\n${b.sections}` : 'There are no sections any more.')
  if (a.slides.length !== b.slides.length) out.push(`There are ${plural(b.slides.length, 'slide')} now, ${a.slides.length} before.`)
  b.slides.forEach((s, i) => {
    const old = before.get(s.id)
    if (!old) {
      out.push(`Slide ${i + 1} is new.`)
      return
    }
    if (old.s.revision === s.revision && old.s.notes === s.notes && old.s.animations === s.animations && old.s.comments === s.comments) return
    const lines: string[] = []
    for (const [sid, line] of s.shapes) {
      const was = old.s.shapes.get(sid)
      if (was === undefined) lines.push(`  - added ${line}`)
      else if (was !== line) lines.push(`  - changed ${line}`)
    }
    for (const [sid, line] of old.s.shapes) if (!s.shapes.has(sid)) lines.push(`  - deleted ${line}`)
    if (old.s.notes !== s.notes) lines.push(`  notes now: ${clip(s.notes, 300) || '(none)'}`)
    if (old.s.animations !== s.animations) lines.push(`  animations now: ${s.animations ? `\n${s.animations}` : '(none)'}`)
    if (old.s.comments !== s.comments) lines.push(`  comments now: ${s.comments ? `\n${s.comments}` : '(none)'}`)
    const kept = s.order.filter((sid) => old.s.order.includes(sid))
    if (kept.join() !== old.s.order.filter((sid) => s.order.includes(sid)).join()) lines.push(`  restacked, back to front now: ${s.order.map((sid) => `"${sid}"`).join(', ')}`)
    if (old.i !== i) out.push(`Slide ${old.i + 1} moved to ${i + 1}.`)
    if (lines.length) out.push(`Slide ${i + 1}:`, ...lines)
  })
  return out.join('\n')
}
