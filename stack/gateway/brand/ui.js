// wagudesk additions to IronClaw's WebUI, injected by the gateway (deferred):
// the team's LLM credit left this month, in the top bar (/__wgd/credit:
// limit, remaining, used this month, reset date; nothing shown when the LLM
// has no credit to show). Refreshed every 5 minutes, when the tab comes
// back, and on click. The app re-renders its top bar: the pill is put back.
// With the central sign-in (wgd-auth), a sign-out icon last in the top bar.
(() => {
  const css = `
    #wgd-credit { display: inline-flex; align-items: center; gap: 8px; height: 32px; padding: 0 10px; border: 0;
      border-radius: 8px; background: transparent; color: var(--v2-text-muted, #5b6075);
      font: 500 13px var(--font-sans, system-ui), sans-serif; cursor: pointer; white-space: nowrap; }
    #wgd-credit:hover { background: var(--v2-surface-muted, #f0ebe3); color: var(--v2-text-strong, #1a1d3a); }
    #wgd-credit:focus-visible { outline: 2px solid var(--v2-accent, #6d4ae8); outline-offset: 1px; }
    #wgd-credit .wgd-gauge { width: 36px; height: 6px; border-radius: 3px; background: var(--v2-surface-muted, #f0ebe3);
      overflow: hidden; flex: none; box-shadow: inset 0 0 0 1px var(--v2-panel-border, #e6e1d8); }
    #wgd-credit .wgd-fill { display: block; height: 100%; border-radius: 3px; background: var(--v2-accent, #6d4ae8); }
    #wgd-credit[data-level=low] .wgd-fill { background: #e5a823; }
    #wgd-credit[data-level=low] .wgd-amount { color: var(--v2-warning-text, #8a5a00); }
    #wgd-credit[data-level=out] .wgd-fill { background: #e5534b; }
    #wgd-credit[data-level=out] .wgd-amount { color: var(--v2-danger-text, #c42b2b); }
    #wgd-credit .wgd-amount { color: var(--v2-text-strong, #1a1d3a); font-variant-numeric: tabular-nums; }
    @media (max-width: 640px) { #wgd-credit .wgd-label, #wgd-credit .wgd-gauge { display: none; } }
    #wgd-signout { display: inline-flex; align-items: center; justify-content: center; width: 32px; height: 32px;
      border-radius: 8px; color: var(--v2-text-muted, #6b6b80); }
    #wgd-signout:hover { background: var(--v2-surface-muted, #f0ebe3); color: var(--v2-text-strong, #1a1d3a); }
    #wgd-signout:focus-visible { outline: 2px solid var(--v2-accent, #6d4ae8); outline-offset: 1px; }`

  const money = (n) => `${(Math.round(n * 100) / 100).toFixed(2).replace('.', ',')} $`
  const day = (iso) => {
    try { return new Date(iso).toLocaleDateString('fr-FR', { day: 'numeric', month: 'long' }) } catch { return '' }
  }

  let pill = null, last = null, queued = false, out = null

  /** Sign-out (only with the central sign-in: /__wgd/auth/mode says "sso"). */
  async function signout() {
    try {
      const r = await fetch("/__wgd/auth/mode", { cache: "no-store" })
      if (!r.ok || (await r.text()).trim() !== "sso") return
    } catch { return }
    out = document.createElement("a")
    out.id = "wgd-signout"
    out.href = "/__wgd/auth/logout"
    out.title = "Se déconnecter"
    out.setAttribute("aria-label", "Se déconnecter")
    out.innerHTML = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="M16 17l5-5-5-5"/><path d="M21 12H9"/></svg>`
    place()
  }

  function build() {
    pill = document.createElement('button')
    pill.id = 'wgd-credit'
    pill.type = 'button'
    pill.hidden = true
    const label = document.createElement('span')
    label.className = 'wgd-label'
    label.textContent = 'Crédit IA'
    const gauge = document.createElement('span')
    gauge.className = 'wgd-gauge'
    gauge.setAttribute('aria-hidden', 'true')
    const fill = document.createElement('span')
    fill.className = 'wgd-fill'
    gauge.append(fill)
    const amount = document.createElement('span')
    amount.className = 'wgd-amount'
    pill.append(label, gauge, amount)
    pill.addEventListener('click', () => refresh())
  }

  function render(c) {
    if (!c || typeof c.remaining !== 'number' || typeof c.limit !== 'number' || c.limit <= 0) {
      pill.hidden = true
      return
    }
    const left = Math.max(0, c.remaining)
    const ratio = Math.min(1, left / c.limit)
    pill.dataset.level = left <= 0.005 ? 'out' : ratio < 0.25 ? 'low' : 'ok'
    pill.querySelector('.wgd-fill').style.width = `${Math.round(ratio * 100)}%`
    pill.querySelector('.wgd-amount').textContent = pill.dataset.level === 'out' ? 'épuisé' : money(left)
    const period = c.reset === 'monthly' ? 'ce mois' : c.reset === 'weekly' ? 'cette semaine' : c.reset === 'daily' ? "aujourd'hui" : ''
    const parts = [`Crédit IA de l'équipe : ${money(left)} restants sur ${money(c.limit)}${period ? ` ${period}` : ''}`]
    if (typeof c.used_month === 'number') parts.push(`utilisé ce mois : ${money(c.used_month)}`)
    if (typeof c.extra_left === 'number' && c.extra_left > 0.005) parts.push(`dont crédit en plus : ${money(c.extra_left)} (gardé jusqu'à épuisement)`)
    if (c.resets_at) parts.push(`remis à ${money(c.limit)} le ${day(c.resets_at)}`)
    if (pill.dataset.level === 'out') parts.push("l'assistant ne peut plus répondre avant la remise à zéro")
    const text = parts.join(' · ')
    pill.title = `${text} (cliquer pour actualiser)`
    pill.setAttribute('aria-label', text)
    pill.hidden = false
    place()
  }

  async function refresh() {
    try {
      const r = await fetch('/__wgd/credit', { credentials: 'same-origin', cache: 'no-store' })
      if (r.status === 404) { last = null; render(null); return }
      if (!r.ok) return // keep what is shown
      last = await r.json()
      render(last)
    } catch { /* offline: keep what is shown */ }
  }

  /** The credit first in the top bar's icons (before the Terminal button,
   *  vm.js), the sign-out last. */
  function place() {
    const header = document.querySelector("header")
    const group = header?.querySelector(":scope > .ml-auto") || header?.lastElementChild
    if (!group) return
    if (pill && !pill.hidden && group.firstElementChild !== pill) group.prepend(pill)
    if (out && group.lastElementChild !== out) group.append(out)
  }
  function schedule() {
    if (queued) return
    queued = true
    requestAnimationFrame(() => { queued = false; place() })
  }

  function init() {
    const style = document.createElement('style')
    style.textContent = css
    document.head.append(style)
    build()
    new MutationObserver(schedule).observe(document.body, { childList: true, subtree: true })
    refresh()
    signout()
    setInterval(refresh, 5 * 60 * 1000)
    document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') refresh() })
  }

  if (document.body) init()
  else addEventListener('DOMContentLoaded', init)
})()
