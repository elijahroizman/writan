import { useEffect } from 'react'
import { useDocxEditor, useFontFamily, useParagraphStyle, usePageSetup, slotCommand } from '../engine/word/react'
import { insertImageFile } from '../engine/word/Pages'
import { useWorkspace } from '../state/workspace'
import { getEditor } from '../state/workspace'
import { request } from './device'

const slots = [
  'text.bold',
  'text.italic',
  'text.underline',
  'text.strike',
  'alignment.left',
  'alignment.center',
  'alignment.right',
  'alignment.justify',
  'list.bullet',
  'list.numbered',
  'list.indent',
  'list.outdent',
  'insert.pageBreak',
] as const
const papers: Record<string, number[]> = { Letter: [12240, 15840], A4: [11906, 16838], Legal: [12240, 20160], A5: [8391, 11906] }

// Only send inspector state on open or after a command. Typing stays inside the editor.
export function WordInspector({
  id,
  paper,
  togglePaper,
  chart,
  comment,
  shared,
}: {
  id: string
  paper: boolean
  togglePaper: () => void
  chart: () => void
  comment: () => void
  shared: boolean
}) {
  const editor = useDocxEditor()
  const font = useFontFamily()
  const style = useParagraphStyle()
  const { apply } = usePageSetup()
  useEffect(() => {
    if (!editor) return
    const receive = async (event: Event) => {
      if (useWorkspace.getState().activeId !== id) return
      const [command, value, second] = (event as CustomEvent<string[]>).detail
      const s = editor.state
      const slot = slots.find((key) => key === command)
      try {
        if (slot) {
          const cmd = slotCommand(editor, slot)
          if (cmd.isEnabled) cmd.execute()
        } else
          switch (command) {
            case 'open':
              ;(document.activeElement as HTMLElement)?.blur()
              break
            case 'resume':
              editor.focus()
              return
            case 'style':
              style.setValue(value)
              break
            case 'font':
              font.setValue(value)
              break
            case 'size':
              editor.run({ cmd: 'size', halfPoints: Math.max(2, Math.min(800, Number(value))) })
              break
            case 'spacing':
              editor.run({ cmd: 'lineSpacing', value: Number(value) })
              break
            case 'color':
              editor.run({ cmd: 'color', hex: value })
              break
            case 'highlight':
              editor.run({ cmd: 'highlight', name: s.highlight && s.highlight !== 'none' ? 'none' : 'yellow' })
              break
            case 'paper':
              togglePaper()
              break
            case 'layout': {
              const [short, long] = papers[value]
              const landscape = second === 'landscape'
              apply({
                pageWidthTwips: landscape ? long : short,
                pageHeightTwips: landscape ? short : long,
                orientation: landscape ? 'landscape' : 'portrait',
              })
              break
            }
            case 'orientation': {
              const page = JSON.parse(editor.doc.pageSetup())
              if (page.orientation !== value)
                apply({
                  pageWidthTwips: page.pageHeightTwips,
                  pageHeightTwips: page.pageWidthTwips,
                  orientation: value === 'landscape' ? 'landscape' : 'portrait',
                })
              break
            }
            case 'margin':
              apply({ ['margin' + value + 'Twips']: Math.round(Number(second) * 1440) })
              break
            case 'table':
              editor.run({ cmd: 'insertTable', rows: Number(value), cols: Number(second) })
              return
            case 'pageNumber':
              editor.run({ cmd: 'pageField', field: 'PAGE' })
              return
            case 'note':
              if (!shared) editor.run({ cmd: 'insertFootnote', text: value })
              return
            case 'chart':
              chart()
              return
            case 'comment':
              comment()
              return
            case 'link':
              getEditor(id)?.actions?.['docx.link']?.()
              return
            case 'photo': {
              const bytes = Uint8Array.from(atob(value), (c) => c.charCodeAt(0))
              await insertImageFile(editor, new File([bytes], 'Photo.jpg', { type: 'image/jpeg' }))
              return
            }
          }
        const current = editor.state
        const page = JSON.parse(editor.doc.pageSetup())
        const w = Math.min(page.pageWidthTwips, page.pageHeightTwips),
          h = Math.max(page.pageWidthTwips, page.pageHeightTwips)
        await request('wordState', {
          id,
          style: current.style ?? '',
          styles: style.options,
          font: current.font ?? '',
          fonts: font.options,
          size: current.size ?? 22,
          spacing: current.lineSpacing ?? 1,
          color: current.color ?? '000000',
          highlight: !!current.highlight && current.highlight !== 'none',
          active: slots.filter((key) => slotCommand(editor, key).isActive),
          disabled: slots.filter((key) => !slotCommand(editor, key).isEnabled),
          selection: current.hasSelection,
          shared,
          paper: command === 'paper' ? !paper : paper,
          page: Object.keys(papers).find((key) => Math.abs(papers[key][0] - w) < 40 && Math.abs(papers[key][1] - h) < 40) ?? 'Custom',
          orientation: page.orientation,
          margins: page.marginsTwips,
        })
      } catch (e) {
        void request('error', { message: e instanceof Error ? e.message : String(e) })
      }
    }
    window.addEventListener('wordInspector', receive)
    return () => window.removeEventListener('wordInspector', receive)
  }, [editor, font, style, apply, id, paper, togglePaper, chart, comment, shared])
  return null
}
