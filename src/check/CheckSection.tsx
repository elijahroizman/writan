// The sidebar's Check block: the layout check's problems for the open document. Clicking one
// selects it in the document; its button fixes it. The first check waits for the Check button,
// since it lays out the whole document; after that the list follows changes.

import { useEffect, useRef, useState } from 'react'
import { Button, Section } from '../components/ui'
import { Count } from '../editors/blocks'
import { checkDocument, checkReady, fixProblem, selectProblem, type Checked, type Problem } from './index'
import './check.css'

/** The rest of the check works without the code for blank pages. */
const NO_GAPS = 'Blank pages weren’t checked. Check your internet connection.'

/** How long the document has to stay unchanged before it's checked again. */
const SETTLE_MS = 800

export function CheckSection({ doc }: { doc: Checked }) {
  const engine = doc.engine
  const [problems, setProblems] = useState<Problem[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [picked, setPicked] = useState<string | null>(null)
  const docRef = useRef(doc)
  docRef.current = doc

  const run = () => {
    try {
      const d = docRef.current
      setProblems(checkDocument(d))
      setError(d.kind === 'docx' && !d.engine.commandsHere ? NO_GAPS : null)
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
    }
  }

  const start = async () => {
    await checkReady(doc).catch(() => {})
    if (docRef.current.engine === engine && !engine.disposed) run()
  }

  // Once checked, check again when the document settles after a change. The engine is watched
  // here, not through state, so a caret or cell move doesn't render the block.
  const checked = problems !== null
  useEffect(() => {
    if (!checked) return
    let timer = 0
    const unsubscribe = engine.subscribe(() => {
      window.clearTimeout(timer)
      timer = window.setTimeout(run, SETTLE_MS)
    })
    return () => {
      unsubscribe()
      window.clearTimeout(timer)
    }
  }, [engine, checked])

  // A new document starts unchecked.
  useEffect(() => {
    setProblems(null)
    setPicked(null)
  }, [engine])

  const fix = (p: Problem) => {
    try {
      // Checked again first: the document may have changed since the list was made. If the list
      // is different now, it's shown instead, so the button never fixes something else.
      const now = checkDocument(docRef.current)
      const key = (list: Problem[]) => list.map((x) => `${x.id}\n${x.text}`).join('\n\n')
      if (problems && key(now) !== key(problems)) {
        setProblems(now)
        setError(null)
        return
      }
      fixProblem(docRef.current, p.id, p.text)
      run()
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
    }
  }

  return (
    <Section title="Check" actions={<Count n={problems?.length} />}>
      {problems === null ? (
        <Button block onClick={() => void start()}>
          Check layout
        </Button>
      ) : problems.length === 0 ? (
        <p className="ed-empty">No problems found</p>
      ) : (
        <ul className="check-list" aria-label="Layout problems">
          {problems.map((p) => (
            <li key={p.id} className={`check-item ${picked === p.id ? 'on' : ''}`}>
              <button
                type="button"
                className="check-text"
                onClick={() => {
                  setPicked(p.id)
                  selectProblem(docRef.current, p)
                }}
              >
                <span className="check-where">{p.where}</span>
                {p.text}
              </button>
              {p.fix && p.apply && (
                <Button className="check-fix" onClick={() => fix(p)}>
                  {p.fix}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {error && (
        <p role="alert" className="ed-empty">
          {error}
        </p>
      )}
    </Section>
  )
}
