import { useState, type ReactNode } from 'react'
import {
  AlignCenter,
  AlignJustify,
  AlignLeft,
  AlignRight,
  Bold,
  Camera,
  Check,
  ChevronRight,
  Highlighter,
  Image,
  IndentDecrease,
  IndentIncrease,
  Italic,
  KeyboardOff,
  Link,
  List,
  ListOrdered,
  ListTree,
  MessageCircle,
  Minus,
  Plus,
  Sigma,
  SquarePen,
  Strikethrough,
  Table2,
  Underline,
  Undo2,
} from 'lucide-react'
import {
  useDocxEditor,
  useEditorCommand,
  useEditorValueCommand,
  useFontFamily,
  useParagraphStyle,
  useHyperlinkPopup,
} from '../engine/word/react'
import { insertImageFile } from '../engine/word/Pages'
import { pickImages, showError } from '../lib/platform'
import { TableSizePicker } from '../components/ui'
import { useWorkspace } from '../state/workspace'
import { Segments, Row } from './Controls'

export type WordPanel = 'Format' | 'Insert' | 'Comments'
function Command({ slot, label, children }: { slot: Parameters<typeof useEditorCommand>[0]; label: string; children: ReactNode }) {
  const cmd = useEditorCommand(slot)
  return (
    <button
      aria-label={label}
      disabled={!cmd.isEnabled}
      aria-pressed={cmd.isActive}
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => cmd.execute()}
    >
      {children}
    </button>
  )
}
const emphasis = (
  <>
    <Command slot="text.bold" label="Bold">
      <Bold />
    </Command>
    <Command slot="text.italic" label="Italic">
      <Italic />
    </Command>
    <Command slot="text.underline" label="Underline">
      <Underline />
    </Command>
  </>
)
function dismissKeyboard() {
  ;(document.activeElement as HTMLElement | null)?.blur()
}
export function WordBar({ open, typing }: { open: (panel: WordPanel) => void; typing: boolean }) {
  const editor = useDocxEditor()
  return typing ? (
    <div className="m-quick" onMouseDown={(e) => e.preventDefault()}>
      <Command slot="history.undo" label="Undo">
        <Undo2 />
      </Command>
      <button aria-label="Format" onClick={() => open('Format')}>
        Aa
      </button>
      {emphasis}
      <button aria-label="Insert" onClick={() => open('Insert')}>
        <Plus />
      </button>
      <button aria-label="Hide keyboard" onClick={dismissKeyboard}>
        <KeyboardOff />
      </button>
    </div>
  ) : (
    <>
      <button aria-label="Outline" onClick={() => useWorkspace.getState().toggleLeft()}>
        <ListTree />
      </button>
      <button aria-label="Format" onClick={() => open('Format')}>
        Aa
      </button>
      <button aria-label="Insert" onClick={() => open('Insert')}>
        <Plus />
      </button>
      <button aria-label="Comments" onClick={() => open('Comments')}>
        <MessageCircle />
      </button>
      <button className="m-blue m-edit" aria-label="Edit" onClick={() => editor?.focus()}>
        <SquarePen />
      </button>
    </>
  )
}

const colours = ['#2b2c31', '#3478f6', '#a378dc', '#e94b60', '#ff994a', '#ffc733', '#32af7b']
const names = ['Black', 'Blue', 'Purple', 'Red', 'Orange', 'Yellow', 'Green']
export function Format({ page }: { page: ReactNode }) {
  const [part, setPart] = useState<'Text' | 'Paragraph' | 'Page'>('Text')
  const style = useParagraphStyle(),
    font = useFontFamily()
  const size = useEditorValueCommand('font.size'),
    color = useEditorValueCommand('text.color'),
    highlight = useEditorValueCommand('text.highlight'),
    spacing = useEditorValueCommand('list.lineSpacing')
  const pt = (size.value ?? 24) / 2
  const selected = color.value?.toLowerCase()
  return (
    <>
      <Segments options={['Text', 'Paragraph', 'Page']} value={part} change={setPart} />
      {part === 'Page' ? (
        page
      ) : (
        <>
          {part === 'Text' && (
            <>
              <div className="m-group">
                <label className="m-row">
                  Style
                  <select aria-label="Style" value={style.value ?? ''} onChange={(e) => style.setValue(e.target.value)}>
                    {style.options.map((s) => (
                      <option key={s.styleId} value={s.styleId}>
                        {s.name === 'Normal' ? 'Body' : s.name}
                      </option>
                    ))}
                  </select>
                  <ChevronRight size={17} />
                </label>
                <div className="m-row m-font">
                  <select aria-label="Font" value={font.value ?? ''} onChange={(e) => font.setValue(e.target.value)}>
                    {font.options.map((f) => (
                      <option key={f}>{f}</option>
                    ))}
                  </select>
                  <button aria-label="Smaller" disabled={pt <= 1} onClick={() => size.execute((pt - 1) * 2)}>
                    <Minus />
                  </button>
                  {pt} pt
                  <button aria-label="Larger" disabled={pt >= 400} onClick={() => size.execute((pt + 1) * 2)}>
                    <Plus />
                  </button>
                </div>
                <div className="m-choices">
                  {emphasis}
                  <Command slot="text.strike" label="Strikethrough">
                    <Strikethrough />
                  </Command>
                  <button
                    aria-label="Highlight"
                    aria-pressed={!!highlight.value && highlight.value !== 'none'}
                    onClick={() => highlight.execute(highlight.value && highlight.value !== 'none' ? 'none' : 'yellow')}
                  >
                    <Highlighter />
                  </button>
                </div>
              </div>
              <h3>Text colour</h3>
              <div className="m-colours">
                {colours.map((hex, i) => {
                  const on = selected === hex || (i === 0 && (!selected || selected === '#000000'))
                  return (
                    <button
                      aria-label={names[i]}
                      key={hex}
                      aria-pressed={on}
                      onClick={() => color.execute(hex)}
                      style={{ background: hex }}
                    >
                      {on && <Check />}
                    </button>
                  )
                })}
              </div>
            </>
          )}
          <div className="m-group">
            <div className="m-choices">
              <Command slot="alignment.left" label="Align left">
                <AlignLeft />
              </Command>
              <Command slot="alignment.center" label="Center">
                <AlignCenter />
              </Command>
              <Command slot="alignment.right" label="Align right">
                <AlignRight />
              </Command>
              <Command slot="alignment.justify" label="Justify">
                <AlignJustify />
              </Command>
              <Command slot="list.bullet" label="Bulleted list">
                <List />
              </Command>
              <Command slot="list.numbered" label="Numbered list">
                <ListOrdered />
              </Command>
            </div>
            {part === 'Paragraph' && (
              <>
                <label className="m-row">
                  Line spacing
                  <select aria-label="Line spacing" value={spacing.value ?? 1} onChange={(e) => spacing.execute(Number(e.target.value))}>
                    {[...new Set([...spacing.options, spacing.value ?? 1])]
                      .sort((a, b) => a - b)
                      .map((n) => (
                        <option key={n}>{n}</option>
                      ))}
                  </select>
                  <ChevronRight size={17} />
                </label>
                <div className="m-choices">
                  <Command slot="list.outdent" label="Decrease indent">
                    <IndentDecrease />
                  </Command>
                  <Command slot="list.indent" label="Increase indent">
                    <IndentIncrease />
                  </Command>
                </div>
              </>
            )}
          </div>
        </>
      )}
    </>
  )
}

export function Insert({
  camera,
  comment,
  math,
  headerFooter,
  close,
}: {
  camera: () => void
  comment: () => void
  math: () => void
  headerFooter: (where: 'header' | 'footer') => void
  close: () => void
}) {
  const editor = useDocxEditor(),
    link = useHyperlinkPopup()
  const [table, setTable] = useState(false)
  const pageBreak = useEditorCommand('insert.pageBreak')
  const act = (fn: () => void) => () => {
    close()
    fn()
  }
  const photo = async () => {
    try {
      const [file] = await pickImages()
      if (file && editor) {
        await insertImageFile(editor, file)
        close()
      }
    } catch (e) {
      void showError(String(e))
    }
  }
  return (
    <>
      <div className="m-options">
        <button onClick={camera}>
          <Camera />
          Camera
        </button>
        <button onClick={() => void photo()}>
          <Image />
          Photo
        </button>
        <button aria-expanded={table} onClick={() => setTable(!table)}>
          <Table2 />
          Table
        </button>
        <button onClick={act(math)}>
          <Sigma />
          Equation
        </button>
        <button disabled={!editor?.state.hasSelection} onClick={act(link.openAtCaret)}>
          <Link />
          Link
        </button>
        <button onClick={comment}>
          <MessageCircle />
          Comment
        </button>
      </div>
      {table && (
        <TableSizePicker
          onPick={(rows, cols) => {
            editor?.run({ cmd: 'insertTable', rows, cols })
            close()
          }}
        />
      )}
      <div className="m-group">
        <Row onClick={act(pageBreak.execute)}>Page break</Row>
        <Row onClick={act(() => headerFooter('header'))}>Header</Row>
        <Row onClick={act(() => headerFooter('footer'))}>Footer</Row>
      </div>
    </>
  )
}
