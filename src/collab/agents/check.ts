// The layout check for agents: check_document lists what the sidebar's Check block lists for
// the same document, and fix_problem makes the same fixes its buttons make (src/check/).

import type { SheetsEngine } from '../../engine/sheets/engine'
import type { SlidesEngine } from '../../engine/slides/engine'
import type { WordEngine } from '../../engine/word/engine'
import { checkDocument, type Checked, fixProblem, type Problem } from '../../check'
import { type Answer, type Args, doc, need, plural, str, type Tool, ToolError } from './common'

export const CHECK_TOOLS: Tool[] = [
  {
    name: 'check_document',
    description:
      'Checks how a document is laid out, measured with the real fonts, and lists each problem with its id and fix: text that runs past its box, titles that move between slides, shapes nearly lined up, a few in another font or size, text hard to read on its background, fonts this computer lacks; in Word, a line alone at the top or bottom of a page, empty headings, and why a page is blank or ends early; in Excel, numbers stored as text and #REF! formulas. Run it before you finish with a document, and after big changes.',
    inputSchema: { type: 'object', properties: { document: doc }, required: ['document'] },
  },
  {
    name: 'fix_problem',
    description: 'Fixes a problem check_document listed, as its fix says, or every problem that has a fix. Then says what’s left. Look at the result with view_document.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        problem: { type: 'string', description: 'Its id from check_document, or "all".' },
      },
      required: ['document', 'problem'],
    },
  },
]

type Engine = WordEngine | SlidesEngine | SheetsEngine

const checked = (kind: 'docx' | 'pptx' | 'xlsx', engine: Engine) => ({ kind, engine }) as Checked

function line(p: Problem): string {
  return `- ${p.id} (${p.where}): ${p.text}${p.fix && p.apply ? ` Fix: ${p.fix}.` : ''}`
}

/** The problems as an answer: each on a line, and how to fix them. */
function listing(problems: Problem[]): string {
  if (!problems.length) return 'No layout problems found.'
  const fixable = problems.filter((p) => p.apply).length
  return [
    `${plural(problems.length, 'problem')}:`,
    ...problems.map(line),
    fixable ? `fix_problem with problem: an id fixes one; "all" fixes ${fixable === 1 ? 'the one' : `all ${fixable}`} with a fix.` : 'None has a fix Writan can make; change those parts yourself.',
  ].join('\n')
}

export function runCheckTool(name: string, kind: 'docx' | 'pptx' | 'xlsx', engine: Engine, args: Args): Answer {
  const d = checked(kind, engine)
  // (The code for it didn't load.)
  const unread = d.kind === 'docx' && !d.engine.commandsHere ? '\nBlank pages and large gaps weren’t checked: part of Writan couldn’t be downloaded.' : ''
  if (name === 'check_document') return { text: `${listing(checkDocument(d))}${unread}` }
  const id = need(str(args, 'problem'), 'problem, an id from check_document or "all"').trim()
  const done: string[] = []
  /**
   * Makes the fix through fixProblem, as the sidebar's button does, and says whether it worked:
   * the problem is gone, or there are fewer problems than before. One the engine can't make stays.
   */
  const resolves = (p: Problem) => {
    const before = checkDocument(d).length
    if (!fixProblem(d, p.id, p.text)) return false
    const after = checkDocument(d)
    return after.length < before || !after.some((x) => x.id === p.id && x.text === p.text)
  }
  if (id === 'all') {
    // Each fix moves things, so the document is checked again before the next one. A fix that
    // leaves its problem isn't tried again; one that worked frees its id for whatever takes it.
    const stuck = new Set<string>()
    for (let n = 0; n < 60; n++) {
      const next = checkDocument(d).find((p) => p.apply && !stuck.has(`${p.id}\n${p.text}`))
      if (!next) break
      if (resolves(next)) done.push(`- ${next.id}: ${next.fix}.`)
      else stuck.add(`${next.id}\n${next.text}`)
    }
    if (!done.length) throw new ToolError(stuck.size ? 'Writan tried every fix, and none of them removed its problem. check_document lists them.' : 'Nothing to fix: no problem has a fix. check_document lists them.')
  } else {
    const p = checkDocument(d).find((x) => x.id === id)
    if (!p) throw new ToolError(`There’s no problem “${id}” now. It may be fixed already; check_document lists what’s left.`)
    if (!p.apply) throw new ToolError(`${p.id} has no fix Writan can make. ${p.text}`)
    if (!resolves(p)) throw new ToolError(`Writan made the fix (${p.fix}), but ${p.id} is still there. Fix it yourself, or undo.`)
    done.push(`- ${p.id}: ${p.fix}.`)
  }
  return {
    text: `Fixed ${plural(done.length, 'problem')}:\n${done.join('\n')}`,
    after: () => {
      const left = checkDocument(d)
      return `\nNow: ${left.length ? listing(left) : 'no layout problems.'}`
    },
  }
}
