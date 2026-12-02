// Writan's camera. For now it only shows what the camera sees: reading the dots a desktop
// document will carry, to join it, comes later. The native camera (Swift and Kotlin) replaces
// this web view preview when it lands.
import { SwitchCamera, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { hasNative, native } from './native'

/** Writan's page in the phone's Settings app, where the camera is allowed. */
async function openAppSettings() {
  try {
    if (hasNative()) return void (await native('openSettings'))
  } catch {
    // An older build without the command: try the URL.
  }
  try {
    const { openUrl } = await import('@tauri-apps/plugin-opener')
    await openUrl('app-settings:')
  } catch {
    // Nothing opens it here (the browser preview).
  }
}

/** The viewfinder's four corners, drawn as one picture so WebKit paints them over the video. */
function Reticle() {
  const r = 10
  const l = 30
  const corner = (d: string) => <path d={d} fill="none" stroke="currentColor" strokeWidth="4" strokeLinecap="round" />
  return (
    <svg className="m-reticle" viewBox="0 0 200 200" aria-hidden="true">
      {corner(`M2 ${l} V${r + 2} Q2 2 ${r + 2} 2 H${l}`)}
      {corner(`M${200 - l} 2 H${198 - r} Q198 2 198 ${r + 2} V${l}`)}
      {corner(`M2 ${200 - l} V${198 - r} Q2 198 ${r + 2} 198 H${l}`)}
      {corner(`M${200 - l} 198 H${198 - r} Q198 198 198 ${198 - r} V${200 - l}`)}
    </svg>
  )
}

export default function MobileCamera({ onClose }: { onClose: () => void }) {
  const video = useRef<HTMLVideoElement>(null)
  const [facing, setFacing] = useState<'environment' | 'user'>('environment')
  /** Why there's no picture: no camera (a simulator), or not allowed. */
  const [failed, setFailed] = useState<'none' | 'denied' | null>(null)
  const [playing, setPlaying] = useState(false)
  /** A picture has come through: switching cameras keeps its button while the other one starts. */
  const [played, setPlayed] = useState(false)

  useEffect(() => {
    let stream: MediaStream | null = null
    let stopped = false
    setFailed(null)
    setPlaying(false)
    navigator.mediaDevices
      ?.getUserMedia({ video: { facingMode: facing }, audio: false })
      .then((s) => {
        if (stopped) return s.getTracks().forEach((t) => t.stop())
        stream = s
        if (video.current) video.current.srcObject = s
      })
      .catch((err: unknown) => setFailed(err instanceof DOMException && err.name === 'NotFoundError' ? 'none' : 'denied'))
    if (!navigator.mediaDevices) setFailed('none')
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
      {/* Hidden until frames arrive, so it never shows letterboxed or as a black box first. */}
      <video
        ref={video}
        autoPlay
        playsInline
        muted
        onPlaying={() => {
          setPlaying(true)
          setPlayed(true)
        }}
        data-playing={playing || undefined}
      />
      {playing && <Reticle />}
      {failed === 'none' && <p className="m-camera-note">This device has no camera.</p>}
      {failed === 'denied' && (
        <div className="m-camera-denied">
          <h2>Allow the camera</h2>
          <p>Writan needs the camera to scan. Turn it on for Writan in Settings.</p>
          <button type="button" className="m-primary" onClick={() => void openAppSettings()}>
            Open Settings
          </button>
        </div>
      )}
      <div className="m-camera-top">
        <button type="button" className="m-round m-glass" aria-label="Close" onClick={onClose}>
          <X size={20} />
        </button>
      </div>
      {/* Only with a picture to switch from: with no camera, or none allowed, there's nothing to switch. */}
      {played && !failed && (
        <div className="m-camera-bottom">
          <button type="button" className="m-round m-glass" aria-label="Switch camera" onClick={() => setFacing(facing === 'environment' ? 'user' : 'environment')}>
            <SwitchCamera size={19} />
          </button>
        </div>
      )}
    </div>
  )
}
