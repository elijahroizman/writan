import { useEffect, useRef, useState } from 'react'
import { CameraOff, RotateCcw, FileText, Share, X } from 'lucide-react'
import { importFile, send } from './files'
import { useWorkspace } from '../state/workspace'

// Only room codes. Never open an arbitrary URL or join directly from a camera frame.
export function handoffCode(payload: string) {
  return /^WRT1:(\d{6})$/.exec(payload)?.[1]
}

export function Camera({
  close,
  join,
  insert,
}: {
  insert?: (file: File) => Promise<void>
  close: () => void
  join: (code: string) => void
}) {
  const video = useRef<HTMLVideoElement>(null)
  const [photo, setPhoto] = useState<Blob>()
  const [url, setUrl] = useState('')
  const [code, setCode] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [ready, setReady] = useState(false)
  useEffect(() => {
    if (photo) {
      const src = URL.createObjectURL(photo)
      setUrl(src)
      return () => URL.revokeObjectURL(src)
    }
    let stopped = false
    let stream: MediaStream | undefined
    let timer: number
    const stop = () => stream?.getTracks().forEach((track) => track.stop())
    const start = async () => {
      const v = video.current!
      stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: { ideal: 'environment' }, width: { ideal: 1920 }, height: { ideal: 1080 } },
      })
      if (stopped) return stop()
      v.srcObject = stream
      await v.play()
      if (stopped) return
      setReady(true)
      if (localStorage.getItem('mobile.detect') === 'off') return
      const { default: decode } = await import('jsqr')
      const canvas = document.createElement('canvas')
      const ctx = canvas.getContext('2d', { willReadFrequently: true })!
      let seen = 0
      function detect() {
        if (stopped) return
        if (!document.hidden && v.readyState >= 2 && v.videoWidth) {
          const size = Math.min(v.videoWidth, v.videoHeight)
          if (canvas.width !== Math.min(size, 480)) canvas.width = canvas.height = Math.min(size, 480)
          ctx.drawImage(v, (v.videoWidth - size) / 2, (v.videoHeight - size) / 2, size, size, 0, 0, canvas.width, canvas.height)
          const frame = ctx.getImageData(0, 0, canvas.width, canvas.height)
          const match = handoffCode(decode(frame.data, frame.width, frame.height, { inversionAttempts: 'dontInvert' })?.data ?? '')
          if (match) {
            seen = Date.now()
            setCode(match)
          } else if (Date.now() - seen > 1400) setCode('')
        }
        timer = window.setTimeout(detect, 400)
      }
      detect()
    }
    start().catch(() => {
      stop()
      if (!stopped) setError('Camera unavailable. Check camera access in Settings or import a photo from Files.')
    })
    return () => {
      stopped = true
      stop()
      clearTimeout(timer)
    }
  }, [photo])

  function capture() {
    const v = video.current!
    const canvas = document.createElement('canvas')
    canvas.width = v.videoWidth
    canvas.height = v.videoHeight
    canvas.getContext('2d')!.drawImage(v, 0, 0)
    canvas.toBlob(
      (blob) => {
        if (!blob) return setError('Couldn’t take the photo. Please try again.')
        setReady(false)
        setCode('')
        setPhoto(blob)
      },
      'image/jpeg',
      0.94,
    )
  }
  async function usePhoto(action: 'pdf' | 'image' | 'share' | 'insert') {
    setBusy(true)
    try {
      if (action === 'insert' && insert) {
        await insert(new File([photo!], 'Photo.jpg', { type: 'image/jpeg' }))
        close()
        return
      }
      const bytes = new Uint8Array(await photo!.arrayBuffer())
      if (action === 'share') return await send('Photo.jpg', bytes)
      const file =
        action === 'pdf'
          ? await importFile('Scan.pdf', await (await import('../lib/pdf/exporter')).exportImageToPdf(bytes, 'Photo.jpg'))
          : await importFile('Photo.jpg', bytes)
      useWorkspace.getState().openFiles([file])
      close()
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="m-camera">
      {photo ? <img src={url} alt="Captured photo" /> : <video ref={video} playsInline muted autoPlay />}
      <button className="m-circle" aria-label="Close camera" disabled={busy} onClick={close}>
        <X />
      </button>
      {error && (
        <div role="alert">
          <CameraOff />
          {error}
        </div>
      )}
      {photo ? (
        <fieldset className="m-photo m-review-photo" disabled={busy}>
          <button
            onClick={() => {
              setPhoto(undefined)
              setError('')
            }}
          >
            <RotateCcw />
            Retake
          </button>
          <button aria-label="Save as PDF" onClick={() => void usePhoto('pdf')}>
            <FileText />
            PDF
          </button>
          <button aria-label="Share photo" onClick={() => void usePhoto('share')}>
            <Share />
            Share
          </button>
          <button className="m-primary" onClick={() => void usePhoto(insert ? 'insert' : 'image')}>
            {insert ? 'Insert photo' : 'Open photo'}
          </button>
        </fieldset>
      ) : code ? (
        <div className="m-photo">
          <b>
            Writan · {code.slice(0, 3)} {code.slice(3)}
          </b>
          <button className="m-primary" onClick={() => join(code)}>
            Continue on this device
          </button>
        </div>
      ) : (
        <button className="m-shutter" disabled={!ready} aria-label="Take photo" onClick={capture} />
      )}
    </div>
  )
}
