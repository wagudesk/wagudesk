// WaguDesk's notifications on this device (audit 5C, agent/src/push.rs): a
// push shows a notification (the task's title and its state, never its
// outcome); a tap opens its thread, in a WaguDesk window already open if
// there is one. Active at once and controlling the open pages (a page it
// doesn't control cannot be navigated: a new window then). Registered by
// every page load (ui/src/lib/device.js), with app-sw.js: the offline page
// and sharing from the phone (Web Share Target).
importScripts('app-sw.js')
self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))

self.addEventListener('push', (e) => {
  let d = {}
  try { d = e.data ? e.data.json() : {} } catch {}
  e.waitUntil(self.registration.showNotification(d.title || 'WaguDesk', {
    body: d.body || '',
    tag: d.tag || undefined,
    data: { url: d.url || '' },
    icon: new URL('brand/apple-touch-icon.png', self.registration.scope).href,
  }))
})

self.addEventListener('notificationclick', (e) => {
  e.notification.close()
  const url = new URL(e.notification.data?.url || '', self.registration.scope).href
  e.waitUntil((async () => {
    const wins = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
    for (const w of wins) {
      if (w.url.startsWith(self.registration.scope)) {
        try {
          await w.focus()
          if (w.navigate && (await w.navigate(url))) return
        } catch {}
        break
      }
    }
    await self.clients.openWindow(url)
  })())
})
