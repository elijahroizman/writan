import { X } from 'lucide-react'
import type { CSSProperties, ReactNode } from 'react'

/** A linked video, or a player of its own, over its poster, with a button to close it. */
export function VideoFrame({ embed, children, style, onClose }: { embed?: string; children?: ReactNode; style: CSSProperties; onClose: () => void }) {
  return (
    // The slide under it handles clicks and presses; the player keeps its own.
    <div className="present-video" style={style} onClick={(e) => e.stopPropagation()} onMouseDown={(e) => e.stopPropagation()}>
      {children}
      {embed && <iframe src={embed} title="Video" allow="autoplay; encrypted-media; picture-in-picture; fullscreen" allowFullScreen referrerPolicy="strict-origin-when-cross-origin" />}
      <button type="button" className="present-video-close" aria-label="Close video" onClick={onClose}>
        <X size={16} />
      </button>
    </div>
  )
}
