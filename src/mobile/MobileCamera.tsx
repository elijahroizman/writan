// Writan's camera. For now it only shows what the camera sees: reading the dots a desktop
// document will carry, to join it, comes later. The native camera (Swift and Kotlin) replaces
// this web view preview when it lands.
import { SwitchCamera, X, Zap } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

export default function MobileCamera({ onClose }: { onClose: () => void }) {
  const video = useRef<HTMLVideoElement>(null)
  const [facing, setFacing] = useState<'environment' | 'user'>('environment')
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    let stream: MediaStream | null = null
    let stopped = false
    setFailed(false)
    navigator.mediaDevices
      ?.getUserMedia({ video: { facingMode: facing }, audio: false })
      .then((s) => {
        if (stopped) return s.getTracks().forEach((t) => t.stop())
        stream = s
        if (video.current) video.current.srcObject = s
      })
      .catch(() => setFailed(true))
    if (!navigator.mediaDevices) setFailed(true)
    return () => {
      stopped = true
      stream?.getTracks().forEach((t) => t.stop())
    }
  }, [facing])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return (
    <div className="m-camera" role="dialog" aria-label="Camera">
      <video ref={video} autoPlay playsInline muted />
      {failed && <p className="m-camera-note">Writan can’t use the camera. Allow it in Settings.</p>}
      <div className="m-reticle" aria-hidden="true">
        <i />
        <i />
        <i />
        <i />
      </div>
      <div className="m-camera-top">
        <button type="button" className="m-round m-glass" aria-label="Close" onClick={onClose}>
          <X size={20} />
        </button>
        <button type="button" className="m-round m-glass" aria-label="Flash">
          <Zap size={18} />
        </button>
      </div>
      <div className="m-camera-bottom">
        <button type="button" className="m-round m-glass" aria-label="Switch camera" onClick={() => setFacing(facing === 'environment' ? 'user' : 'environment')}>
          <SwitchCamera size={19} />
        </button>
      </div>
    </div>
  )
}
