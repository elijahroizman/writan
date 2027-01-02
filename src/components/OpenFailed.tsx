import { useWorkspace } from '../state/workspace'
import { Button, CenterState } from './ui'

/** Why a file didn't open, as a sentence: the engines' reasons start with what they were doing, in small letters. */
function sentence(why: string): string {
  const text = why.replace(/^(Error: |not a readable Office file: )+/, '').replaceAll("'", '’').trim()
  return text && text[0].toUpperCase() + text.slice(1) + (/[.!?…]$/.test(text) ? '' : '.')
}

/** In place of a document that couldn't be opened, with what to do instead. */
export function OpenFailed({ tabId, what, why }: { tabId: string; what: string; why: string | null }) {
  const { closeTab, openDialog } = useWorkspace.getState()
  return (
    <div role="alert">
      <CenterState title={`Couldn’t open this ${what}`}>
        <p className="muted">{sentence(why || 'The file couldn’t be read')}</p>
        <div className="row">
          <Button onClick={() => void closeTab(tabId)}>Close tab</Button>
          <Button variant="primary" onClick={() => void openDialog()}>
            Open another file…
          </Button>
        </div>
      </CenterState>
    </div>
  )
}
