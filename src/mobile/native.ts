import { request } from './device'
import { answerDialog, useDialogs, type DialogRequest } from '../lib/dialogs'

// Use the same command buttons as the editor. Only the active toolbar is observed.
// Buttons stay mounted for editor subscriptions but the visible controls are native.
export function publishTools(id: string, kind: string, keyboard: boolean, update: () => void) {
  const view = document.querySelector<HTMLElement>('.view[data-active=true]')
  if (!view) return
  let previous = ''
  const watched = new WeakSet<Element>()
  const barSelector = '.img-toolbar,.canvas-bar'
  const observer = new MutationObserver(sync)
  function sync() {
    const bar = view!.querySelector(barSelector)
    const sheets = view!.querySelector('.m-sheets')
    for (const group of [bar, sheets]) {
      if (!group || watched.has(group)) continue
      watched.add(group)
      observer.observe(group, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['aria-pressed', 'disabled', 'aria-current', 'aria-label', 'class', 'hidden'],
      })
    }
    const describe = (group: Element | null, prefix: string) =>
      Array.from(group?.querySelectorAll('button') ?? []).flatMap((button, index) => {
        if (kind === 'md' && !!button.closest('.m-quick') !== (keyboard && !!bar?.querySelector('.m-quick'))) return []
        const image = !!button.closest('.img-toolbar')
        if (image && button.closest('[hidden]')) return []
        let label = button.getAttribute('aria-label') || button.textContent || ''
        if (image) {
          label = label.split(' (')[0]
          if (label.startsWith('Select, to crop')) label = 'Select crop'
          if (label === 'Move around') label = 'Pan'
        }
        const key = prefix + index + ':' + label
        button.dataset.iosTool = key
        return [
          {
            id: key,
            label,
            color: button.dataset.color,
            selected:
              button.classList.contains('active') ||
              button.classList.contains('on') ||
              button.getAttribute('aria-pressed') === 'true' ||
              button.getAttribute('aria-current') === 'true',
            disabled: button.disabled,
          },
        ]
      })
    const tools = view!.querySelector('.m-find,.signature-dialog') ? [] : describe(view!.querySelector('.img-toolbar') ?? bar, 'a')
    const data = { id, tools, sheets: describe(sheets, 's') }
    const next = JSON.stringify(data)
    if (next !== previous) {
      previous = next
      void request('tools', data)
      update()
    }
  }
  // The editor module is lazy. Stop observing the whole view once its footer has mounted.
  const mount = new MutationObserver(() => {
    if (view.querySelector(barSelector)) {
      mount.disconnect()
      const body = view.querySelector('.canvas-body')
      if (body) mount.observe(body, { childList: true })
      sync()
    }
  })
  if (!view.querySelector(barSelector)) mount.observe(view, { childList: true, subtree: true })
  else {
    const body = view.querySelector('.canvas-body')
    if (body) mount.observe(body, { childList: true })
  }
  sync()
  return () => {
    observer.disconnect()
    mount.disconnect()
  }
}

// On iPhone the app's questions (Save changes?, errors) appear as system alerts and action sheets
// instead of the desktop message box. One question goes to the host at a time.
export function askNatively() {
  let asking = 0
  const next = ({ queue }: { queue: DialogRequest[] }) => {
    const question = queue[0]
    if (!question || question.id === asking) return
    asking = question.id
    const { id, kind, title, message, buttons, cancelValue } = question
    request<string | null>('ask', { kind, title, message: message ?? null, buttons, cancel: cancelValue }).then(
      (value) => answerDialog(id, buttons.some((b) => b.value === value) ? value! : cancelValue),
      () => answerDialog(id, cancelValue),
    )
  }
  next(useDialogs.getState())
  return useDialogs.subscribe(next)
}
