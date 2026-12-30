// Which of the objects on a slide or sheet is over which, for the selected ones.

import { BringToFront, MoveDown, MoveUp, SendToBack } from 'lucide-react'
import type { ReactNode } from 'react'
import { Act, ActGrid } from '../blocks'
import { useTabbedSidebars } from '../../state/settings'

export type Restack = 'front' | 'forward' | 'backward' | 'back'

const LAYERS: { how: Restack; short: string; label: string; icon: ReactNode }[] = [
  { how: 'front', short: 'To front', label: 'Bring to front', icon: <BringToFront size={15} /> },
  { how: 'back', short: 'To back', label: 'Send to back', icon: <SendToBack size={15} /> },
  { how: 'forward', short: 'Forward', label: 'Bring forward', icon: <MoveUp size={15} /> },
  { how: 'backward', short: 'Backward', label: 'Send backward', icon: <MoveDown size={15} /> },
]

/** `keys` adds a shortcut to what a button says when it's pointed at. `children` are more buttons for the row. */
export function LayerButtons({ onArrange, canArrange, keys = (label) => label, children }: { children?: ReactNode; onArrange: (how: Restack) => void; canArrange: (how: Restack) => boolean; keys?: (label: string, how: Restack) => string }) {
  const tabbed = useTabbedSidebars()
  return (
    <ActGrid icons={tabbed}>
      {LAYERS.map(({ how, short, label, icon }) => (
        <Act key={how} icon={icon} label={short} disabled={!canArrange(how)} title={keys(label, how)} aria-label={label} onClick={() => onArrange(how)} />
      ))}
      {children}
    </ActGrid>
  )
}
