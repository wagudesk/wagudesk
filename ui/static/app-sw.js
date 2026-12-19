// WaguDesk installed on a phone (docs/BACKLOG.md 21), imported by
// push-sw.js (one service worker per scope):
// - offline: a page that says so instead of the browser's error. Only
//   navigations, always from the network first; nothing is cached (the
//   page is behind the gateway's sign-in).
// - sharing to WaguDesk (Web Share Target, site.webmanifest share_target):
//   what the phone shares is kept in this browser (IndexedDB) and the page
//   opens on a new conversation with it as a draft. Nothing reaches the
//   server or the model until the person sends it (ui/src/lib/device.js).
const SHARE_DB = 'wagudesk-share'
const SHARE_PATH = 'partage'
const SHARE_TTL = 24 * 3600 * 1000

function shareDb() {
  return new Promise((ok, no) => {
    const r = indexedDB.open(SHARE_DB, 1)
    r.onupgradeneeded = () => r.result.createObjectStore('drafts')
    r.onsuccess = () => ok(r.result)
    r.onerror = () => no(r.error)
  })
}

async function keepShare(form) {
  const files = form.getAll('files').filter((f) => f && typeof f === 'object' && f.size > 0).slice(0, 10)
  const draft = {
    title: String(form.get('title') || '').slice(0, 500),
    text: String(form.get('text') || '').slice(0, 20000),
    url: String(form.get('url') || '').slice(0, 2000),
    files,
    at: Date.now(),
  }
  const key = crypto.randomUUID()
  const db = await shareDb()
  await new Promise((ok, no) => {
    const tx = db.transaction('drafts', 'readwrite')
    const store = tx.objectStore('drafts')
    // Shares never opened (the page closed before): gone after a day.
    const all = store.openCursor()
    all.onsuccess = () => {
      const c = all.result
      if (!c) return
      if (!(c.value?.at > Date.now() - SHARE_TTL)) c.delete()
      c.continue()
    }
    store.put(draft, key)
    tx.oncomplete = ok
    tx.onerror = () => no(tx.error)
  })
  db.close()
  return key
}

function offlinePage() {
  const home = self.registration.scope
  const html = `<!doctype html><html lang="fr"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="theme-color" content="#2e3440"><title>Hors connexion - WaguDesk</title>
<style>
html,body{height:100%;margin:0;background:#2e3440;color:#eceff4;font:16px/1.5 system-ui,-apple-system,sans-serif}
main{min-height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;padding:24px;box-sizing:border-box;text-align:center}
h1{margin:0;font-size:24px;font-weight:600}p{margin:0;color:#d8dee9;max-width:420px}
a{margin-top:8px;display:inline-block;padding:10px 18px;border-radius:10px;background:#88c0d0;color:#2e3440;text-decoration:none;font-weight:600}
</style></head><body><main>
<svg xmlns="http://www.w3.org/2000/svg" width="56" height="56" viewBox="0 0 64 64" aria-hidden="true"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#88C0D0"/><stop offset="1" stop-color="#5E81AC"/></linearGradient></defs><rect x="2" y="2" width="60" height="60" rx="14" fill="url(#g)"/><path d="M14 24l6 18 7-13 7 13 6-18" fill="none" stroke="#2E3440" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round"/><circle cx="48" cy="38" r="5" fill="#ECEFF4"/></svg>
<h1>Hors connexion</h1>
<p>WaguDesk a besoin du réseau. Vos conversations sont sur le serveur : rien n'est perdu.</p>
<a href="${home}">Réessayer</a>
</main></body></html>`
  return new Response(html, { status: 503, headers: { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' } })
}

self.addEventListener('fetch', (e) => {
  const req = e.request
  const url = new URL(req.url)
  if (req.method === 'POST' && url.href.split('?')[0] === self.registration.scope + SHARE_PATH) {
    e.respondWith((async () => {
      try {
        const key = await keepShare(await req.formData())
        return Response.redirect(`${self.registration.scope}?partage=${key}`, 303)
      } catch {
        return Response.redirect(`${self.registration.scope}?partage=erreur`, 303)
      }
    })())
    return
  }
  if (req.mode === 'navigate' && req.method === 'GET') {
    e.respondWith(fetch(req).catch(() => offlinePage()))
  }
})
