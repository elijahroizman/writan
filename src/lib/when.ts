/** When a comment was written, short enough to go beside its author's name. */
export function when(date: string | Date) {
  const d = new Date(date)
  if (!date || Number.isNaN(d.getTime())) return ''
  const minutes = (Date.now() - d.getTime()) / 60000
  if (minutes < 1) return 'Just now'
  if (minutes < 60) return `${Math.floor(minutes)} min ago`
  if (minutes < 60 * 24 && d.getDate() === new Date().getDate()) return d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
  return d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' })
}
