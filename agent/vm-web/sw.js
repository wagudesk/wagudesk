// The code workspace's base image, kept in this browser: frame.js puts the
// whole image (alpine-dev.erofs?v=<ETag>) in Cache Storage once the machine
// runs; from then on this worker answers the VM's reads (Range requests)
// from it, with the same ETag (unkernel checks every range against the
// image first seen). Not cached yet, another version or anything else:
// the network, untouched. Scope: the frame's folder (<page>/vm/) only.
const CACHE = 'wgd-vm-image'

self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url)
  if (e.request.method !== 'GET' || url.origin !== location.origin || !url.pathname.endsWith('/alpine-dev.erofs') || !url.searchParams.has('v')) return
  e.respondWith(fromCache(e.request))
})

async function fromCache(req) {
  let hit
  try { hit = await (await caches.open(CACHE)).match(req.url) } catch {}
  if (!hit) return fetch(req)
  const blob = await hit.blob()
  const size = blob.size
  const headers = {
    'Content-Type': hit.headers.get('Content-Type') || 'application/octet-stream',
    'Accept-Ranges': 'bytes',
    'Cache-Control': 'no-store'
  }
  for (const h of ['ETag', 'Last-Modified']) {
    const v = hit.headers.get(h)
    if (v) headers[h] = v
  }
  const range = req.headers.get('Range')
  if (!range) return new Response(blob, { status: 200, headers: { ...headers, 'Content-Length': String(size) } })
  const m = /^bytes=(\d*)-(\d*)$/.exec(range.trim())
  if (!m || (m[1] === '' && m[2] === '')) return fetch(req)
  let start, end
  if (m[1] === '') { start = Math.max(0, size - Number(m[2])); end = size - 1 } // the last N bytes
  else { start = Number(m[1]); end = m[2] === '' ? size - 1 : Math.min(Number(m[2]), size - 1) }
  if (start >= size || start > end) {
    return new Response(null, { status: 416, headers: { ...headers, 'Content-Range': `bytes */${size}` } })
  }
  return new Response(blob.slice(start, end + 1), {
    status: 206,
    headers: { ...headers, 'Content-Range': `bytes ${start}-${end}/${size}`, 'Content-Length': String(end - start + 1) }
  })
}
