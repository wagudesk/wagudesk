<script>
  // « Sur cet appareil » (audit 5C): WaguDesk's notifications on this
  // phone or computer, even with the page closed (Web Push, push-sw.js,
  // agent/src/push.rs). On, the states this device gets, a test, off.
  import { onMount } from 'svelte'
  import { base } from './base.js'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  const STATUSES = [['waiting', 'À confirmer'], ['failed', 'Échec'], ['done', 'Finie'], ['interrupted', 'Interrompue']]
  const supported = typeof window !== 'undefined' && 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window
  const ios = typeof navigator !== 'undefined' && /iPhone|iPad|iPod/.test(navigator.userAgent)
  const standalone = typeof window !== 'undefined' && (window.matchMedia?.('(display-mode: standalone)').matches || navigator.standalone)

  let sub = $state(null) // this device's PushSubscription
  let statuses = $state(['waiting', 'failed', 'done', 'interrupted'])
  let key = $state('')
  let permission = $state(supported ? Notification.permission : 'denied')
  let busy = $state(false)
  let error = $state('')
  let note = $state('')

  const b64u = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
  const fromB64u = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0))
  const registration = () => navigator.serviceWorker.register(`${base}/push-sw.js`, { scope: `${base}/` })

  onMount(async () => {
    if (!supported) return
    try {
      const reg = await navigator.serviceWorker.getRegistration(`${base}/`)
      sub = (await reg?.pushManager.getSubscription()) ?? null
      const r = await api.push(sub?.endpoint)
      key = r.key
      if (sub && r.this) statuses = r.this
      else if (sub && !r.this) sub = null // subscribed in the browser, unknown to WaguDesk: off
    } catch (e) { error = e.message }
  })

  async function send(s) {
    await api.pushSubscribe({ endpoint: s.endpoint, p256dh: b64u(s.getKey('p256dh')), auth: b64u(s.getKey('auth')), statuses, label: navigator.userAgent.slice(0, 80) })
  }

  async function turnOn() {
    busy = true; error = ''; note = ''
    try {
      permission = await Notification.requestPermission()
      if (permission !== 'granted') throw new Error('notifications refusées dans ce navigateur : autorisez-les pour ce site dans ses réglages')
      const reg = await registration()
      await navigator.serviceWorker.ready
      const s = (await reg.pushManager.getSubscription()) ?? (await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: fromB64u(key) }))
      await send(s)
      sub = s
      note = 'Activées sur cet appareil.'
    } catch (e) { error = e.message }
    busy = false
  }

  async function setStatuses(k, on) {
    // At least one: a device on with none would show « activées » and get nothing.
    if (!on && statuses.length === 1 && statuses[0] === k) return
    statuses = on ? [...new Set([...statuses, k])] : statuses.filter((x) => x !== k)
    if (!sub) return
    try { await send(sub) } catch (e) { error = e.message }
  }

  async function test() {
    busy = true; error = ''; note = ''
    try { await api.pushTest(); note = 'Envoyée : elle arrive dans quelques secondes.' } catch (e) { error = e.message }
    busy = false
  }

  async function turnOff() {
    busy = true; error = ''; note = ''
    try {
      const endpoint = sub?.endpoint
      await sub?.unsubscribe()
      if (endpoint) await api.pushUnsubscribe(endpoint)
      sub = null
      note = 'Coupées sur cet appareil.'
    } catch (e) { error = e.message }
    busy = false
  }
</script>

<div class="device">
  <div class="head"><Icon name="bell" size={15} /> <strong>Sur cet appareil</strong>
    {#if sub}<span class="chip on">activées</span>{:else}<span class="chip">coupées</span>{/if}
  </div>
  {#if !supported}
    <p class="hint">Ce navigateur ne reçoit pas de notifications de sites.{ios && !standalone ? ' Sur iPhone : ajoutez d\'abord WaguDesk à l\'écran d\'accueil (Partager → Sur l\'écran d\'accueil), puis ouvrez-le de là.' : ''}</p>
  {:else if permission === 'denied' && !sub}
    <p class="hint">Les notifications sont bloquées pour ce site : autorisez-les dans les réglages du navigateur, puis revenez ici.</p>
  {:else}
    <p class="hint">Recevez vos tâches finies, en échec ou à confirmer même quand WaguDesk est fermé. La notification dit le titre et l'état, jamais le contenu.</p>
    {#if sub}
      <div class="sts" role="group" aria-label="Ce que cet appareil reçoit">
        {#each STATUSES as [k, label] (k)}
          {@const last = statuses.length === 1 && statuses.includes(k)}
          <label title={last ? 'Au moins un état : pour ne plus rien recevoir, coupez sur cet appareil' : undefined}><input type="checkbox" id="push-{k}" checked={statuses.includes(k)} disabled={last} onchange={(e) => setStatuses(k, e.currentTarget.checked)} /> {label}</label>
        {/each}
      </div>
      <div class="actions">
        <button class="btn ghost small" disabled={busy} onclick={test}>Envoyer un essai</button>
        <button class="btn ghost small" disabled={busy} onclick={turnOff}>Couper sur cet appareil</button>
      </div>
    {:else}
      <div class="actions"><button class="btn small" disabled={busy || !key} onclick={turnOn}>Activer sur cet appareil</button></div>
    {/if}
  {/if}
  {#if error}<p class="err">{error}</p>{/if}
  {#if note}<p class="ok">{note}</p>{/if}
</div>

<style>
  .device { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 8px; margin-bottom: 12px; }
  .head { display: flex; align-items: center; gap: 8px; color: var(--muted); }
  .head strong { color: var(--ink); }
  .chip { font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .hint { margin: 0; font-size: 13px; color: var(--faint); }
  .sts { display: flex; flex-wrap: wrap; gap: 6px 14px; font-size: 14px; }
  .sts label { display: inline-flex; align-items: center; gap: 6px; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .err { margin: 0; font-size: 13px; color: var(--danger); }
  .ok { margin: 0; font-size: 13px; color: var(--ok); }
</style>
