import { base } from './base.js'
import { ApiError } from './api.js'

// Dictation (agent/src/voice.rs, docs/BACKLOG.md 20). A voice note,
// recorded here or picked as a file, is turned into a small WAV in the
// page (16 kHz mono: what speech needs, and one format the model reads
// whatever the browser records in), sent to the agent, transcribed by the
// team's model and given back as text for the input field. Nothing is
// sent to the conversation: the person reads, corrects, then sends.

/** The longest note (the agent takes about 5 minutes of WAV). */
export const VOICE_SECONDS = 300
const RATE = 16000

/** Whether this browser can record here. */
export function canRecord() {
  return typeof window !== 'undefined' && !!navigator.mediaDevices?.getUserMedia && typeof MediaRecorder !== 'undefined'
}

/** Any audio the browser can play, as a 16 kHz mono 16-bit WAV Blob. */
export async function toWav(blob) {
  const Ctx = window.AudioContext || window.webkitAudioContext
  const ctx = new Ctx()
  let decoded
  try {
    decoded = await ctx.decodeAudioData(await blob.arrayBuffer())
  } catch {
    throw new Error('Enregistrement illisible.')
  } finally {
    ctx.close?.()
  }
  if (decoded.duration > VOICE_SECONDS + 1) throw new Error(`Note trop longue : ${VOICE_SECONDS / 60} minutes au plus.`)
  const frames = Math.max(1, Math.ceil(decoded.duration * RATE))
  const off = new OfflineAudioContext(1, frames, RATE)
  const src = off.createBufferSource()
  src.buffer = decoded
  src.connect(off.destination)
  src.start()
  const pcm = (await off.startRendering()).getChannelData(0)
  const out = new DataView(new ArrayBuffer(44 + pcm.length * 2))
  const str = (o, s) => { for (let i = 0; i < s.length; i++) out.setUint8(o + i, s.charCodeAt(i)) }
  str(0, 'RIFF'); out.setUint32(4, 36 + pcm.length * 2, true); str(8, 'WAVE')
  str(12, 'fmt '); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true)
  out.setUint32(24, RATE, true); out.setUint32(28, RATE * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true)
  str(36, 'data'); out.setUint32(40, pcm.length * 2, true)
  for (let i = 0; i < pcm.length; i++) out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, pcm[i])) * 0x7fff, true)
  return new Blob([out.buffer], { type: 'audio/wav' })
}

/** The note's text (may be empty: nothing heard). */
export async function transcribe(blob) {
  const wav = await toWav(blob)
  const res = await fetch(`${base}/api/v1/voice/transcribe`, { method: 'POST', headers: { 'Content-Type': 'audio/wav' }, body: wav, cache: 'no-store' })
  let json = null
  try { json = await res.json() } catch {}
  if (!res.ok) throw new ApiError(res.status, json?.error || `erreur ${res.status}`, json)
  return String(json?.text ?? '')
}

/** A recording from the microphone: stop() gives its Blob, cancel() drops it. */
export async function record(onTick) {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true })
  const rec = new MediaRecorder(stream)
  const parts = []
  rec.ondataavailable = (e) => { if (e.data?.size) parts.push(e.data) }
  const t0 = Date.now()
  let timer
  const done = new Promise((ok) => {
    rec.onstop = () => {
      clearInterval(timer)
      stream.getTracks().forEach((t) => t.stop())
      ok(new Blob(parts, { type: rec.mimeType || 'audio/webm' }))
    }
  })
  rec.start(250)
  timer = setInterval(() => {
    const s = Math.floor((Date.now() - t0) / 1000)
    onTick?.(s)
    if (s >= VOICE_SECONDS && rec.state === 'recording') rec.stop()
  }, 250)
  return {
    stop: () => { if (rec.state !== 'inactive') rec.stop(); return done },
    cancel: () => { if (rec.state !== 'inactive') rec.stop(); parts.length = 0 },
  }
}
