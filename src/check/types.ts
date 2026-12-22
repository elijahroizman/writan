// What the layout check finds (check/index.ts): one problem, where it is, and its fix. The
// sidebar's Check block, the MCP server's check_document and fix_problem, and `writan check` all
// list the same problems from the same code.

export type ProblemKind =
  | 'overflow'
  | 'title-moves'
  | 'near-align'
  | 'mixed-font'
  | 'mixed-size'
  | 'contrast'
  | 'missing-font'
  | 'widow'
  | 'orphan'
  | 'empty-heading'
  | 'number-as-text'
  | 'broken-reference'
  | 'title-style'
  | 'covered-cells'

/** Where a problem is, to select it. */
export type Place =
  | { slide: number; shape?: string }
  | { paragraph: number[] }
  | { sheet: number; row: number; col: number }

export interface Problem {
  /** The same for the same problem each time the document is checked, so a fix can name it. */
  id: string
  kind: ProblemKind
  /** Where it is, for people: "Slide 3", "Paragraph 12", "Sales!B4". */
  where: string
  /** What's wrong, in one sentence. */
  text: string
  /** The fix, as its button says it. None when there's no fix that is always right. */
  fix?: string
  place: Place
  /** Makes the fix, on the engine that was checked. Left out of JSON. */
  apply?: () => void
}

/** What a problem tells an agent or a terminal: everything but `apply`. */
export function plainProblem(p: Problem) {
  const { id, kind, where, text, fix } = p
  return fix ? { id, kind, where, text, fix } : { id, kind, where, text }
}

export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`
