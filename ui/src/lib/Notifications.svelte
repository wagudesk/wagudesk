<script>
  // « Notifications » (docs/BACKLOG.md 01, agent/src/notify.rs): a task of
  // mine ended, failed or waits for my confirmation. Each opens its thread
  // (read then); kept 30 days. In this page only: nothing leaves wagudesk.
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { notes, loadNotes, readNotes } from './tasks.svelte.js'
  import Icon from './Icon.svelte'
  import PushSettings from './PushSettings.svelte'
  import TelegramSettings from './TelegramSettings.svelte'
  import { app } from './state.svelte.js'

  // embedded: a tab or a part of « Activité »; unreadOnly and limit: its overview (the unread ones, a few).
  let { embedded = false, unreadOnly = false, limit = 0 } = $props()
  let now = $state(Date.now())
  onMount(() => {
    notes.onPage = true
    notes.toast = null
    loadNotes()
    const t = setInterval(() => (now = Date.now()), 30000)
    return () => { clearInterval(t); notes.onPage = false }
  })

  const WHAT = { done: 'Finie', failed: 'Échec', waiting: 'Attend ta confirmation', interrupted: 'Interrompue', shared: 'Partagée avec vous', follow: 'Suivi confié', share_admin: 'Partage géré par une admin' }
  const ICON = { done: 'check', failed: 'alert', waiting: 'shield', interrupted: 'alert', shared: 'users', follow: 'users', share_admin: 'users' }
  const KIND = { chat: 'conversation', background: 'tâche de fond', scheduled: 'tâche planifiée', sub: 'sous-agent', procedure: 'procédure', job: 'commande sur la machine serveur' }
  const when = (d) => {
    const t = new Date(d), s = Math.round((now - t.getTime()) / 1000)
    if (s < 60) return 'à l’instant'
    if (s < 3600) return `il y a ${Math.floor(s / 60)} min`
    if (s < 86400) return t.toLocaleTimeString('fr-CH', { hour: '2-digit', minute: '2-digit' })
    return t.toLocaleDateString('fr-CH', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })
  }

  // The sub-agents of one conversation in one line (backlog 5B), where the
  // first of them was; unfolded on demand.
  const entries = $derived.by(() => {
    const out = [], groups = new Map()
    const list = unreadOnly ? notes.list.filter((n) => !n.read) : notes.list
    for (const n of limit ? list.slice(0, limit) : list) {
      if (n.kind === 'sub' && n.parent) {
        let g = groups.get(n.parent)
        if (!g) { g = { group: true, key: `g:${n.parent}`, parent: n.parent, title: n.parent_title, items: [] }; groups.set(n.parent, g); out.push(g) }
        g.items.push(n)
      } else out.push({ ...n, key: n.id })
    }
    return out.map((e) => (e.group && e.items.length === 1 ? { ...e.items[0], key: e.items[0].id } : e))
  })
  let unfold = $state({})
  const counts = (items) => {
    const c = {}
    for (const n of items) c[n.status] = (c[n.status] ?? 0) + 1
    return Object.entries(c).map(([s, k]) => `${k} ${(WHAT[s] ?? s).toLowerCase()}${k > 1 && s !== 'waiting' ? 's' : ''}`).join(' · ')
  }

  async function open(n) {
    if (!n.read) await readNotes([n.id])
    goto(`${base}/t/${n.thread}`)
  }
</script>

{#snippet note(n, nested = false)}
  <button class="note" class:unread={!n.read} data-status={n.status} onclick={() => open(n)}>
    <span class="ic"><Icon name={ICON[n.status] ?? 'info'} size={16} /></span>
    <span class="body">
      <span class="head">
        <span class="title">{nested ? (n.title || 'Sans titre').replace(/^↳\s*/, '') : n.title || 'Sans titre'}</span>
        <span class="when">{when(n.at)}</span>
      </span>
      <span class="meta">{WHAT[n.status] ?? n.status} · {KIND[n.kind] ?? n.kind}</span>
      {#if n.summary}<span class="summary">{n.summary}</span>{/if}
    </span>
  </button>
{/snippet}

<div class="notes" class:embedded>
  {#if !embedded}<h1>Notifications</h1>{/if}
  <!-- This device's settings first; the list's own line (what it holds, mark all read) just above it. -->
  <!-- Telegram only when the team has it (/me): otherwise not even asked. -->
  {#if !unreadOnly}<PushSettings />{#if app.me?.telegram}<TelegramSettings />{/if}{/if}
  {#if !unreadOnly || notes.unread}
    <div class="top">
      {#if !unreadOnly}<p class="hint">Quand une de vos tâches finit, échoue ou attend votre confirmation. Gardées 30 jours.</p>{/if}
      {#if notes.unread}<button class="btn ghost small" onclick={() => readNotes()}>Tout marquer comme lu</button>{/if}
    </div>
  {/if}
  {#if notes.loaded && !entries.length}
    <p class="empty">{unreadOnly ? 'Rien de nouveau.' : 'Rien pour l\'instant.'}</p>
  {/if}
  <ul>
    {#each entries as e (e.key)}
      <li>
        {#if e.group}
          <div class="group" class:unread={e.items.some((n) => !n.read)}>
            <button class="ghead" aria-expanded={!!unfold[e.parent]} onclick={() => (unfold[e.parent] = !unfold[e.parent])}>
              <span class="ic"><Icon name="layers" size={16} /></span>
              <span class="body">
                <span class="head"><span class="title">{e.items.length} sous-agents · {e.title || 'une conversation'}</span><span class="when">{when(e.items[0].at)}</span></span>
                <span class="meta">{counts(e.items)}</span>
              </span>
              <span class="chev" class:down={unfold[e.parent]}><Icon name="chevron" size={13} /></span>
            </button>
            {#if unfold[e.parent]}
              <div class="gitems">
                <a class="parent" href="{base}/t/{e.parent}">Ouvrir la conversation</a>
                {#each e.items as n (n.id)}{@render note(n, true)}{/each}
              </div>
            {/if}
          </div>
        {:else}
          {@render note(e)}
        {/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .notes { width: 100%; max-width: 780px; margin: 0 auto; padding: 24px 20px; overflow-y: auto; }
  .notes.embedded { padding: 0; max-width: none; overflow: visible; }
  .top { display: flex; align-items: center; gap: 12px; justify-content: space-between; flex-wrap: wrap; margin: 4px 0 12px; }
  .top .btn { margin-left: auto; }
  h1 { font: 600 24px var(--title); margin: 0 0 16px; }
  .hint { font-size: 13px; color: var(--faint); margin: 0; }
  .empty { color: var(--muted); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .note { width: 100%; display: flex; gap: 10px; align-items: flex-start; text-align: left; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); color: inherit; font: inherit; cursor: pointer; }
  .note:hover { border-color: color-mix(in srgb, var(--accent) 40%, var(--line)); }
  .note.unread { border-left: 3px solid var(--accent); }
  .note:not(.unread) { opacity: .78; }
  .ic { flex: none; width: 28px; height: 28px; border-radius: 50%; display: inline-flex; align-items: center; justify-content: center; background: var(--sand); color: var(--muted); }
  [data-status='done'] .ic { background: var(--ok-soft); color: var(--ok); }
  [data-status='failed'] .ic, [data-status='interrupted'] .ic { background: var(--danger-soft); color: var(--danger); }
  [data-status='waiting'] .ic { background: var(--accent-soft); color: var(--accent-text); }
  .body { flex: 1; min-width: 0; display: grid; gap: 2px; }
  .head { display: flex; gap: 8px; align-items: baseline; }
  .title { flex: 1; min-width: 0; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .unread .title { font-weight: 650; }
  .when { flex: none; font-size: 12px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .meta { font-size: 13px; color: var(--muted); }
  .summary { font-size: 13px; color: var(--faint); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .group { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
  .group.unread { border-left: 3px solid var(--accent); }
  .ghead { width: 100%; display: flex; gap: 10px; align-items: flex-start; text-align: left; padding: 10px 12px; border: 0; background: none; color: inherit; font: inherit; cursor: pointer; }
  .chev { flex: none; display: inline-flex; color: var(--faint); transition: transform .12s; align-self: center; }
  .chev.down { transform: rotate(90deg); }
  .gitems { display: grid; gap: 6px; padding: 0 10px 10px 48px; }
  .gitems .note { border-left-width: 1px; }
  .parent { font-size: 13px; }
</style>
