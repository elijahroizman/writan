// Picking the fields to add slicers for, or a timeline.

import { useState } from 'react'
import { Button, Checkbox, Modal, Segmented } from '../../components/ui'

export default function SlicerDialog({ name, fields, onInsert, onClose }: { name: string; fields: [name: string, dates: boolean][]; onInsert: (fields: string[], timeline: boolean) => void; onClose: () => void }) {
  const [picked, setPicked] = useState<string[]>([])
  const [timeline, setTimeline] = useState(false)
  const dates = fields.filter((f) => f[1])
  const shown = timeline ? dates : fields
  const go = () => (onClose(), onInsert(picked, timeline))
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div className="sort-dialog pivot-dialog" role="dialog" aria-modal="true" aria-label="Insert slicers" onKeyDown={(e) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}>
        <h2>Filter {name} with</h2>
        {dates.length > 0 && <Segmented value={timeline ? 'timeline' : 'slicer'} options={[{ value: 'slicer', label: 'Slicers' }, { value: 'timeline', label: 'Timelines' }]} onChange={(v) => (setTimeline(v === 'timeline'), setPicked([]))} />}
        <div className="pivot-fields">
          {shown.map(([field]) => (
            <Checkbox key={field} label={field} checked={picked.includes(field)} onChange={(on) => setPicked(on ? [...picked, field] : picked.filter((f) => f !== field))} />
          ))}
        </div>
        <div className="filter-buttons">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!picked.length} onClick={go}>
            Insert
          </Button>
        </div>
      </div>
    </Modal>
  )
}
