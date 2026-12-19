// WaguDesk on a phone (docs/BACKLOG.md 21): the service worker registered
// at load (no permission asked: notifications are asked for only from
// « Sur cet appareil »), and what the phone shared to WaguDesk (Web Share
// Target, static/app-sw.js), read back as a draft. A draft stays in this
// browser until the person sends it.
import { base } from './base.js'

/** The service worker (push-sw.js with app-sw.js): the offline page and the share target. */
export function registerWorker() {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return
  navigator.serviceWorker.register(`${base}/push-sw.js`, { scope: `${base}/` }).catch(() => {})
}

function shareDb() {
  return new Promise((ok, no) => {
    const r = indexedDB.open('wagudesk-share', 1)
    r.onupgradeneeded = () => r.result.createObjectStore('drafts')
    r.onsuccess = () => ok(r.result)
    r.onerror = () => no(r.error)
  })
}

/** The share kept under `key`, taken out of the browser's storage (read
 *  once): {text, files}, or null when there is none. */
export async function takeShared(key) {
  if (!key || typeof indexedDB === 'undefined') return null
  const db = await shareDb()
  const d = await new Promise((ok, no) => {
    const tx = db.transaction('drafts', 'readwrite')
    const store = tx.objectStore('drafts')
    const r = store.get(key)
    r.onsuccess = () => { store.delete(key); ok(r.result ?? null) }
    r.onerror = () => no(r.error)
  })
  db.close()
  if (!d) return null
  return { text: shareText(d), files: d.files ?? [] }
}

/** The title, the text and the link a phone shares, as one text: what
 *  repeats once (an app often puts the link in the text too). */
export function shareText({ title = '', text = '', url = '' }) {
  const out = []
  for (const s of [title, text, url].map((x) => (x || '').trim())) {
    if (s && !out.some((o) => o.includes(s))) out.push(s)
  }
  return out.join('\n')
}
