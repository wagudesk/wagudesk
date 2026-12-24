<script>
  import '../app.css'
  import '../hljs.css'
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { base } from '#lib/base.js'
  import { app, boot, refreshThreads, refreshCredit } from '#lib/state.svelte.js'
  import { api, forgetPushDevice } from '#lib/api.js'
  import Icon from '#lib/Icon.svelte'
  import Terminal from '#lib/Terminal.svelte'
  import { vm, cur, show } from '#lib/vm.svelte.js'
  import { prefs, setPref } from '#lib/prefs.svelte.js'
  import { tasks, count, viewing, notes } from '#lib/tasks.svelte.js'
  import ThreadPeek from '#lib/ThreadPeek.svelte'
  import Search from '#lib/Search.svelte'
  import Offline from '#lib/Offline.svelte'
  import { registerWorker } from '#lib/device.js'

  let { children } = $props()
  onMount(boot)
  onMount(registerWorker)

  const current = $derived(page.params?.id ?? null)
  // A search typed in the sidebar: its results instead of the list.
  let searching = $state(false)

  // The conversations (chats) by age: today, yesterday, this week, older.
  // The rest (sub-agents, scheduled and background runs) is in « Activité ».
  // Those another member shared with me apart, first (docs/BACKLOG.md 09;
  // any kind: a task's run shared on its own too).
  const isChat = (t) => !t.kind || t.kind === 'chat'
  const groups = $derived.by(() => {
    const now = new Date(), day = 86400000
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
    const g = [['Partagées avec vous', []], ['Aujourd\'hui', []], ['Hier', []], ['7 derniers jours', []], ['Plus ancien', []]]
    for (const t of app.threads.filter((t) => isChat(t) || t.shared_by)) {
      if (t.shared_by) { g[0][1].push(t); continue }
      const at = new Date(t.updated_at).getTime()
      g[at >= start ? 1 : at >= start - day ? 2 : at >= start - 7 * day ? 3 : 4][1].push(t)
    }
    return g.filter(([, l]) => l.length)
  })
  const ROLE = { read: 'lecture', write: 'participation' }

  async function remove(t) {
    if (!confirm(`Supprimer la conversation « ${t.title || 'Sans titre'} » ?`)) return
    try {
      await api.remove(t.id)
      app.threads = app.threads.filter((x) => x.id !== t.id)
      if (current === t.id) goto(`${base}/`)
    } catch (e) { alert(e.message) }
  }

  // Signing out: this device stops getting the member's notifications first.
  async function signOut(e) {
    e.preventDefault()
    const href = e.currentTarget.href
    await forgetPushDevice()
    location.href = href
  }

  const money = (n) => `${(Math.round(n * 100) / 100).toFixed(2).replace('.', ',')} $`
  const credit = $derived.by(() => {
    const c = app.credit
    if (!c || typeof c.remaining !== 'number' || typeof c.limit !== 'number' || c.limit <= 0) return null
    const left = Math.max(0, c.remaining), ratio = Math.min(1, left / c.limit)
    const level = left <= 0.005 ? 'out' : ratio < 0.25 ? 'low' : 'ok'
    let title = `Crédit IA de l'équipe : ${money(left)} restants sur ${money(c.limit)}`
    if (typeof c.extra_left === 'number' && c.extra_left > 0.005) title += ` · dont crédit en plus : ${money(c.extra_left)}`
    if (level === 'out') title += ' · l\'assistant ne peut plus répondre avant la remise à zéro'
    return { level, pct: Math.round(ratio * 100), text: level === 'out' ? 'épuisé' : money(left), title }
  })
  // Where the messages go (BACKLOG 22): the model's host; the team's own
  // endpoint is named as such, and nothing goes elsewhere if it is down.
  const where = $derived.by(() => {
    const l = app.me?.llm
    if (!l?.host) return null
    const sent = 'Vos messages, vos pièces jointes et les résultats des outils sont envoyés à'
    // The team's own providers (configured on the team page): the chat's
    // provider and model.
    if (l.team) {
      const kinds = { openrouter: 'OpenRouter', openai: 'OpenAI', anthropic: 'Anthropic', gemini: 'Google Gemini', mistral: 'Mistral', infomaniak: 'Infomaniak', groq: 'Groq', mammouth: 'mammouth.ai', azure: 'Azure OpenAI', bedrock: 'AWS Bedrock' }
      const name = kinds[l.kind] ?? l.host
      return { text: `${name} · ${l.model}`, title: `${sent} ${name} (${l.host}), le fournisseur configuré par l'équipe, modèle ${l.model}. Pas de crédit wagudesk : le fournisseur facture l'équipe directement.` }
    }
    const name = l.host === 'openrouter.ai' ? 'OpenRouter' : l.host
    return l.own
      ? { text: `${name} (modèle de l'équipe)`, title: `${sent} ${name}, le modèle choisi par l'équipe, et à lui seul : s'il ne répond pas, rien ne part ailleurs.` }
      : { text: name, title: `${sent} ${name}, qui les transmet au fournisseur du modèle choisi pour l'équipe.` }
  })

  $effect(() => { page.url.pathname; app.side = false; app.peek = null })
  // A phone: Esc closes the menu (a search being cleared keeps it: Search.svelte).
  const onkeydown = (e) => { if (e.key === 'Escape' && !e.defaultPrevented && app.side) { e.preventDefault(); app.side = false } }

  // Tâches: the badge (waiting for me); Notifications: unread (notify.rs); the thread on screen.
  const badge = $derived(count())
  const waitingIds = $derived(new Set(tasks.list.filter((t) => t.status === 'waiting').map((t) => t.id)))
  $effect(() => viewing(current))

  // The bar above the page: the conversation on screen (or the page's name).
  const heading = $derived.by(() => {
    if (current) return app.threads.find((t) => t.id === current)?.title || (app.view?.id === current ? app.view.title : null) || 'Sans titre'
    const p = page.url.pathname
    if (p.endsWith('/activite')) return 'Activité'
    if (p.endsWith('/activite/tache')) return 'Tâche planifiée'
    if (p.endsWith('/confirmations')) return 'Confirmations'
    if (p.endsWith('/connecteurs')) return 'Connecteurs'
    if (p.endsWith('/github')) return 'Pull requests'
    if (p.endsWith('/skills')) return 'Skills'
    if (p.endsWith('/acces-api')) return 'Accès API'
    if (p.endsWith('/evaluation')) return 'Évaluation'
    if (p.endsWith('/memoire')) return 'Mémoire'
    return 'Nouvelle conversation'
  })
</script>

{#snippet threadRow(t, nested = false)}
  <div class="thread" class:on={t.id === current} class:nested class:shared-in={t.shared_by}>
    <a href="{base}/t/{t.id}" title={t.shared_by ? `${t.title || 'Sans titre'} · partagée par ${t.shared_by_name}` : t.title || 'Sans titre'}>
      {#if t.running}<span class="live" aria-label="en cours"></span>{:else if waitingIds.has(t.id)}<span class="wait" aria-label="attend votre confirmation"></span>{/if}
      <span class="title-col">
        <span class="title">{nested ? (t.title || 'Sans titre').replace(/^↳\s*/, '') : t.title || 'Sans titre'}</span>
        {#if t.shared_by}<span class="by">Partagé par {t.shared_by_name} · {ROLE[t.role] ?? t.role}{t.follow === app.me?.login ? ' · suivi' : ''}</span>{/if}
      </span>
      {#if t.shared}<span class="sh" title="Partagée avec {t.shared} personne{t.shared > 1 ? 's' : ''}" aria-label="partagée"><Icon name="users" size={13} /></span>{/if}
    </a>
    {#if !t.shared_by}<button class="icon del" aria-label="Supprimer" title="Supprimer" onclick={() => remove(t)}><Icon name="trash" size={15} /></button>{/if}
  </div>
{/snippet}

<svelte:window {onkeydown} />
<svelte:head><title>{app.me?.team ? `${app.me.team} - WaguDesk` : 'WaguDesk'}</title></svelte:head>

{#if app.error}
  <div class="fatal">
    <img src="{base}/brand/icon.svg" alt="" width="48" height="48" />
    <h1>{app.error.status === 403 ? 'Accès réservé à l\'équipe' : app.error.status === 401 ? 'Connexion requise' : 'WaguDesk est injoignable'}</h1>
    <p>{app.error.status === 403 ? 'Votre compte ne fait pas partie de cette équipe.' : app.error.status === 401 ? 'Reconnectez-vous pour continuer.' : 'Réessayez dans un instant.'}</p>
    <button class="btn" onclick={() => location.reload()}>Réessayer</button>
  </div>
{:else}
  <div class="shell" class:side-open={app.side}>
    <aside class="side">
      <div class="brand">
        <a href="{base}/" class="logo"><img src="{base}/brand/logo.svg" alt="" width="28" height="28" /><span>WaguDesk</span></a>
        <button class="icon only-mobile" aria-label="Fermer" onclick={() => (app.side = false)}><Icon name="close" /></button>
      </div>
      <a class="btn new" href="{base}/"><Icon name="plus" size={16} /> Nouvelle conversation</a>
      <a class="tasks-link" class:on={page.url.pathname === `${base}/activite`} href="{base}/activite" title="Ce que l'assistant fait pour vous, ce qui attend votre confirmation, ce qui est nouveau">
        <Icon name="tasks" size={16} /> <span>Activité</span>
        {#if badge.running}<span class="live" aria-label="{badge.running} en cours"></span>{/if}
        {#if badge.waiting + badge.unread}<span class="badge" class:waits={badge.waiting} aria-label="{badge.waiting} en attente, {badge.unread} non lues">{badge.waiting + badge.unread}</span>{/if}
      </a>
      <Search bind:active={searching} />
      <nav class="threads" aria-label="Conversations" hidden={searching}>
        {#each groups as [label, list]}
          <div class="group">{label}</div>
          {#each list as t (t.id)}
            {@render threadRow(t)}
          {/each}
        {:else}
          {#if app.me}<p class="none">Vos conversations apparaîtront ici.</p>{/if}
        {/each}
      </nav>
      {#if app.me?.code}
        <button class="term" class:on={vm.open} aria-pressed={vm.open} onclick={() => show(!vm.open)}>
          <Icon name="terminal" size={16} /> <span>Terminal</span><span class="dot" data-state={cur().state}></span>
        </button>
      {/if}
      {#if app.me?.memory}<a class="term" class:on={page.url.pathname.endsWith('/memoire')} href="{base}/memoire" title="Ce que l'assistant retient de vous et de l'équipe"><Icon name="brain" size={16} /> <span>Mémoire</span></a>{/if}
      <a class="term" class:on={page.url.pathname.endsWith('/confirmations')} href="{base}/confirmations"><Icon name="shield" size={16} /> <span>Confirmations</span></a>
      {#if app.me?.role === 'admin' || app.me?.role === 'owner'}<a class="term" class:on={page.url.pathname.endsWith('/connecteurs')} href="{base}/connecteurs" title="Les outils tiers que l'assistant peut consulter"><Icon name="plug" size={16} /> <span>Connecteurs</span></a>{/if}
      {#if app.me?.skills}<a class="term" class:on={page.url.pathname.endsWith('/skills')} href="{base}/skills" title="Des méthodes prêtes à l'emploi, relues avant d'entrer dans la mémoire"><Icon name="spark" size={16} /> <span>Skills</span></a>{/if}
      {#if app.me?.trajectories}<a class="term" class:on={page.url.pathname.endsWith('/evaluation')} href="{base}/evaluation" title="Exporter des conversations choisies, relues et masquées, pour comparer des modèles"><Icon name="down" size={16} /> <span>Évaluation</span></a>{/if}
      {#if app.me?.github}<a class="term" class:on={page.url.pathname.endsWith('/github')} href="{base}/github" title="Les dépôts GitHub où l'assistant peut ouvrir une pull request en brouillon"><Icon name="layers" size={16} /> <span>Pull requests</span></a>{/if}
      {#if app.me?.api_tokens}<a class="term" class:on={page.url.pathname.endsWith('/acces-api')} href="{base}/acces-api" title="Vos jetons personnels pour piloter vos conversations depuis un terminal ou un script"><Icon name="lock" size={16} /> <span>Accès API</span></a>{/if}
      {#if app.me?.team_url}<a class="term" href={app.me.team_url}><Icon name="users" size={16} /> <span>Gérer l'équipe</span></a>{/if}
      {#if app.me?.admin_url}<a class="term" href={app.me.admin_url}><Icon name="crown" size={16} /> <span>Administration</span></a>{/if}
      <div class="me">
        {#if credit}
          <button class="credit" data-level={credit.level} title={credit.title} onclick={refreshCredit}>
            <span>Crédit IA</span><span class="gauge"><span style="width:{credit.pct}%"></span></span><span class="amt">{credit.text}</span>
          </button>
        {/if}
        {#if where}<p class="where" title={where.title}><span>IA</span><b>{where.text}</b></p>{/if}
        <div class="who">
          <span class="initial">{(app.me?.name || app.me?.login || '?').slice(0, 1).toUpperCase()}</span>
          <span class="name">{app.me?.name || app.me?.login || ''}</span>
          {#if app.sso}<a class="icon" href="/__wgd/auth/logout" onclick={signOut} title="Se déconnecter" aria-label="Se déconnecter"><Icon name="out" size={17} /></a>{/if}
        </div>
      </div>
    </aside>
    <button class="scrim" aria-label="Fermer le menu" onclick={() => (app.side = false)}></button>
    <main class="main">
      <header class="top">
        <button class="icon menu only-mobile" aria-label="Conversations" onclick={() => { app.side = true; refreshThreads() }}><Icon name="menu" />{#if badge.waiting + badge.unread}<span class="dot-badge"></span>{/if}</button>
        <h2 class="t" title={heading}>{heading}</h2>
        {#if app.me?.code}<button class="icon only-mobile" class:on={vm.open} aria-label="Terminal" aria-pressed={vm.open} onclick={() => show(!vm.open)}><Icon name="terminal" /></button>{/if}
        {#if current && app.view?.id === current && app.view.access === 'owner' && app.view.kind !== 'sub'}<button class="icon share-btn" aria-label="Partager la conversation" title="Partager la conversation" onclick={() => setPref('panel', true)}><Icon name="users" /></button>{/if}
        {#if current}<button class="icon" class:on={prefs.panel} aria-label="Infos de la conversation" title="Infos de la conversation" aria-pressed={prefs.panel} onclick={() => setPref('panel', !prefs.panel)}><Icon name="panel" /></button>{/if}
        <a class="icon only-mobile" href="{base}/" aria-label="Nouvelle conversation"><Icon name="plus" /></a>
      </header>
      <Offline />
      {@render children()}
      {#if app.me?.code}<Terminal />{/if}
    </main>
  </div>
  {#if app.peek}<ThreadPeek id={app.peek} onclose={() => (app.peek = null)} />{/if}
  {#if notes.toast}
    <div class="toast" role="status" data-status={notes.toast.status}>
      <a href="{base}/t/{notes.toast.thread}" onclick={() => (notes.toast = null)}>
        <strong>{notes.toast.title || 'Sans titre'}</strong>
        <span>{({ done: 'Finie', failed: 'Échec', waiting: 'Attend ta confirmation', interrupted: 'Interrompue', shared: 'Partagée avec vous', follow: 'Suivi confié' })[notes.toast.status] ?? notes.toast.status}{notes.toast.summary ? ` · ${notes.toast.summary}` : ''}</span>
      </a>
      <button class="icon" aria-label="Fermer" onclick={() => (notes.toast = null)}><Icon name="close" size={14} /></button>
    </div>
  {/if}
{/if}

<style>
  .shell { display: grid; grid-template-columns: 276px 1fr; height: 100dvh; }
  .side { display: flex; flex-direction: column; min-height: 0; background: var(--wg-side); border-right: 1px solid var(--wg-rule); padding: 20px 15px 12px; gap: 10px; }
  .brand { display: flex; align-items: center; justify-content: space-between; padding: 0 6px; }
  .logo { display: inline-flex; align-items: center; gap: 9px; text-decoration: none; color: var(--ink); font: 600 19px var(--title); letter-spacing: -.01em; }
  .logo img { border-radius: var(--wg-radius-sm); }
  .new { justify-content: flex-start; }
  .threads { flex: 1; overflow-y: auto; margin: 0 -4px; padding: 0 4px; }
  .group { font-size: 10.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .09em; color: var(--wg-muted); padding: 14px 8px 5px; }
  .thread { position: relative; display: flex; align-items: center; border-radius: 9px; }
  .thread a { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; padding: 7px 8px; color: var(--wg-text); text-decoration: none; font-size: 13px; border-radius: 9px; }
  .thread:hover, .thread.on { background: var(--wg-surface); }
  .thread.on a { font-weight: 550; }
  .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .title-col { flex: 1; min-width: 0; display: grid; }
  .by { font-size: 11.5px; color: var(--wg-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sh { flex: none; display: inline-flex; color: var(--wg-muted); }
  .live { width: 7px; height: 7px; border-radius: 50%; background: var(--accent); flex: none; animation: pulse 1.4s infinite; }
  @keyframes pulse { 50% { opacity: .35; } }
  .del { width: 28px; height: 28px; opacity: 0; position: absolute; right: 4px; background: var(--sand-2); }
  .thread:hover .del, .del:focus-visible { opacity: 1; }
  .none { font-size: 13px; color: var(--faint); padding: 8px; }
  /* Under the top bar, never over the composer and its Send/Stop (QA #37). */
  .toast { position: fixed; z-index: 50; right: max(16px, env(safe-area-inset-right, 0px)); top: calc(64px + env(safe-area-inset-top, 0px)); max-width: min(380px, calc(100vw - 32px)); display: flex; align-items: flex-start; gap: 6px; padding: 10px 10px 10px 14px; border-radius: 12px; border: 1px solid var(--wg-line); border-left: 3px solid var(--accent); background: var(--wg-surface); box-shadow: var(--shadow); animation: rise .2s ease both; }
  .toast[data-status='failed'], .toast[data-status='interrupted'] { border-left-color: var(--danger); }
  .toast[data-status='done'] { border-left-color: var(--ok); }
  .toast a { flex: 1; min-width: 0; display: grid; gap: 2px; color: var(--wg-text); text-decoration: none; font-size: 13px; }
  .toast a span { color: var(--wg-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  @keyframes rise { from { transform: translateY(-8px); opacity: 0 } to { transform: none; opacity: 1 } }
  @media (prefers-reduced-motion: reduce) { .toast { animation: none } }
  .me { border-top: 1px solid var(--wg-rule); padding-top: 10px; display: grid; gap: 6px; }
  .credit { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 8px; border: 0; border-radius: 8px; background: transparent; color: var(--muted); font-size: 13px; cursor: pointer; }
  .credit:hover { background: var(--sand-2); }
  .gauge { width: 44px; height: 6px; border-radius: 3px; background: var(--sand-2); overflow: hidden; box-shadow: inset 0 0 0 1px var(--line); }
  .gauge span { display: block; height: 100%; background: var(--accent); }
  .credit[data-level='low'] .gauge span { background: var(--wg-warn); } .credit[data-level='low'] .amt { color: var(--warn); }
  .credit[data-level='out'] .gauge span { background: var(--wg-error); } .credit[data-level='out'] .amt { color: var(--danger); }
  .amt { margin-left: auto; color: var(--ink); font-variant-numeric: tabular-nums; font-weight: 550; }
  .where { display: flex; align-items: baseline; gap: 8px; margin: 0; padding: 0 8px; color: var(--muted); font-size: 12px; min-width: 0; }
  .where b { font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who { display: flex; align-items: center; gap: 9px; padding: 2px 4px; }
  .initial { width: 25px; height: 25px; border-radius: 50%; background: var(--wg-surface-2); color: var(--wg-text); display: inline-flex; align-items: center; justify-content: center; font-weight: 600; font-size: 13px; flex: none; }
  .name { flex: 1; min-width: 0; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .main { min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  .term { display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 8px; border: 0; border-radius: 8px; background: transparent; color: var(--muted); font: inherit; font-size: 14px; cursor: pointer; }
  .term:hover { background: var(--sand-2); color: var(--ink); }
  a.term { text-decoration: none; }
  .term.on { background: var(--accent-soft); color: var(--accent-text); }
  .term .dot { margin-left: auto; width: 7px; height: 7px; border-radius: 50%; display: none; }
  .term .dot[data-state='booting'] { display: block; background: var(--wg-warn); animation: pulse 1s infinite alternate; }
  .term .dot[data-state='ready'] { display: block; background: var(--wg-ok); }
  .term .dot[data-state='error'] { display: block; background: var(--wg-error); }
  .top .on { color: var(--accent-text); }
  .tasks-link { display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 8px; border-radius: 8px; color: var(--muted); text-decoration: none; font-size: 14px; }
  .tasks-link:hover { background: var(--sand-2); color: var(--ink); }
  .tasks-link.on { background: var(--accent-soft); color: var(--accent-text); }
  .tasks-link .live { margin-left: auto; }
  .badge { margin-left: auto; min-width: 20px; height: 20px; padding: 0 6px; border-radius: 999px; background: var(--sand-2); color: var(--ink); font-size: 12px; font-weight: 600; display: inline-flex; align-items: center; justify-content: center; }
  .tasks-link .live + .badge { margin-left: 0; }
  .badge.waits { background: var(--accent); color: var(--on-accent); }
  .wait { width: 7px; height: 7px; border-radius: 50%; background: var(--wg-warn); flex: none; }
  .menu { position: relative; }
  .dot-badge { position: absolute; top: 6px; right: 6px; width: 8px; height: 8px; border-radius: 50%; background: var(--accent); }
  .top { display: flex; align-items: center; gap: 6px; flex: none; height: 56px; padding: 0 16px 0 26px; border-bottom: 1px solid var(--wg-rule); background: var(--paper); }
  .top .t { flex: 1; min-width: 0; margin: 0; font: 600 15px var(--title); color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .only-mobile { display: none; }
  .scrim { display: none; }

  @media (max-width: 860px) {
    .shell { grid-template-columns: 1fr; }
    .side { position: fixed; inset: 0 auto 0 0; width: min(300px, 86vw); z-index: 20; transform: translateX(-102%); transition: transform .2s ease; border-right: 1px solid var(--wg-line); }
    .side-open .side { transform: none; }
    .side-open .scrim { display: block; position: fixed; inset: 0; z-index: 10; border: 0; background: rgba(20, 23, 29, .6); }
    .only-mobile { display: inline-flex; }
    .top { padding: 0 10px; }
    .top .t { text-align: center; font-size: 14px; }
    .del { opacity: 1; background: transparent; position: static; }
  }

  .fatal { height: 100dvh; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; text-align: center; padding: 24px; }
  .fatal h1 { font: 600 24px var(--title); margin: 0; }
  .fatal p { margin: 0; color: var(--muted); }
</style>
