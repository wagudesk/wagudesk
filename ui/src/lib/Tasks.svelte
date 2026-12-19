<script>
  // The member's tasks (docs/BACKGROUND.md §3): waiting for a confirmation,
  // in progress, ended. For each: the step (current tool, calls, usage),
  // open the thread, cancel, confirm a waiting gate (the thread's gate
  // endpoint, as from the thread). `compact`: for a side panel.
  import { onMount } from 'svelte'
  import { base } from './base.js'
  import { api } from './api.js'
  import { tasks, answered } from './tasks.svelte.js'
  import { toolLabel } from './tools.js'
  import Tool from './Tool.svelte'
  import Icon from './Icon.svelte'

  // embedded: a tab of « Activité » (its own heading there); show: all, active (waiting and running) or ended.
  let { compact = false, embedded = false, show = 'all' } = $props()
  let error = $state('')
  let now = $state(Date.now())

  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(t)
  })

  const waiting = $derived(tasks.list.filter((t) => t.status === 'waiting'))
  const going = $derived(tasks.list.filter((t) => t.status === 'running' || t.status === 'queued'))
  // Finies: the tasks (not the conversations) by default; a filter for each kind (backlog 4A).
  const FILTERS = [['tasks', 'Tâches'], ['scheduled', 'Planifiées'], ['sub', 'Sous-agents'], ['chat', 'Conversations'], ['all', 'Tout']]
  let filter = $state('tasks')
  const keep = (t) => filter === 'all' || (filter === 'tasks' ? t.kind !== 'chat' : filter === 'scheduled' ? t.kind === 'scheduled' || t.kind === 'background' : t.kind === filter)
  const allEnded = $derived(tasks.list.filter((t) => !['waiting', 'running', 'queued'].includes(t.status)))
  const ended = $derived(allEnded.filter((t) => compact || keep(t)).slice(0, compact ? 8 : 30))

  const STATUS = { queued: 'En file', running: 'En cours', waiting: 'À confirmer', done: 'Finie', failed: 'Échec', cancelled: 'Annulée', interrupted: 'Interrompue' }

  function elapsed(from, to) {
    if (!from) return ''
    const s = Math.max(0, Math.round(((to ? new Date(to).getTime() : now) - new Date(from).getTime()) / 1000))
    return s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, '0')}` : `${Math.floor(s / 3600)} h ${String(Math.floor(s / 60) % 60).padStart(2, '0')}`
  }
  const tokens = (u) => {
    const n = (u?.input_tokens ?? 0) + (u?.output_tokens ?? 0)
    return n >= 1000 ? `${(n / 1000).toFixed(1).replace('.', ',')} k jetons` : n ? `${n} jetons` : ''
  }
  const cost = (u) => (u?.cost > 0.0005 ? `${u.cost.toFixed(3).replace('.', ',')} $` : '')
  const when = (d) => {
    const t = new Date(d), day = 86400000
    if (now - t.getTime() < day) return t.toLocaleTimeString('fr-CH', { hour: '2-digit', minute: '2-digit' })
    return t.toLocaleDateString('fr-CH', { day: 'numeric', month: 'short' })
  }

  async function cancel(t) {
    error = ''
    try { await api.cancel(t.id) } catch (e) { error = e.message }
  }

  async function answer(t, call, allow) {
    error = ''
    try {
      await api.answer(t.id, call, allow)
      answered(t.id, call)
    } catch (e) { error = e.message }
  }
</script>

{#snippet row(t)}
  <li class="task" data-status={t.status}>
    <div class="head">
      <span class="chip" data-status={t.status}>{#if t.status === 'running' || t.status === 'queued'}<span class="live"></span>{/if}{STATUS[t.status] ?? t.status}</span>
      <a class="title" href="{base}/t/{t.id}">{t.title || 'Sans titre'}</a>
      {#if t.status === 'running' || t.status === 'queued'}
        <button class="btn ghost small" onclick={() => cancel(t)} title="Arrêter cette tâche"><Icon name="stop" size={14} /> Annuler</button>
      {/if}
    </div>
    <div class="step">
      {#if t.status === 'running' && t.run?.tool}
        <span class="tool"><Icon name="tool" size={13} /> {toolLabel(t.run.tool).label}</span>
      {:else if t.status === 'running'}
        <span class="tool">Réfléchit…</span>
      {:else if t.status === 'queued'}
        <span class="tool">Attend une place</span>
      {/if}
      {#if t.run}
        {#if t.run.calls}<span>{t.run.calls} appel{t.run.calls > 1 ? 's' : ''}</span>{/if}
        {#if tokens(t.run.usage)}<span>{tokens(t.run.usage)}</span>{/if}
        {#if cost(t.run.usage)}<span>{cost(t.run.usage)}</span>{/if}
        {#if t.run.model}<span class="model" title="Modèle utilisé">{t.run.model}</span>{/if}
        {#if t.run.trigger === 'resume'}<span>reprise après redémarrage</span>{/if}
        {#if ['running', 'queued'].includes(t.status)}<span>{elapsed(t.run.started_at)}</span>{:else if t.updated_at}<span>{when(t.updated_at)}</span>{/if}
      {/if}
    </div>
    {#if t.summary && t.status !== 'running'}<p class="summary">{t.summary}</p>{/if}
    {#if t.status === 'waiting'}
      {#each t.gates ?? [] as g (g.id)}
        <Tool call={g} gate={g} onanswer={(call, allow) => answer(t, call, allow)} />
      {/each}
    {/if}
  </li>
{/snippet}

<section class="tasks" class:compact class:embedded>
  {#if !compact && !embedded}<h1>Tâches</h1>{/if}
  {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
  {#if !tasks.loaded}
    <p class="none">Chargement…</p>
  {:else if !tasks.list.length}
    <p class="none">Rien pour l'instant. Ce que l'assistant fait pour vous apparaîtra ici, même si vous fermez la page.</p>
  {:else}
    {#if show !== 'ended' && waiting.length}
      <h2>En attente de vous <span class="n">{waiting.length}</span></h2>
      <ul>{#each waiting as t (t.id)}{@render row(t)}{/each}</ul>
    {/if}
    {#if show !== 'ended' && going.length}
      <h2>En cours <span class="n">{going.length}</span></h2>
      <ul>{#each going as t (t.id)}{@render row(t)}{/each}</ul>
    {/if}
    {#if show !== 'active' && allEnded.length}
      <h2>Finies</h2>
      {#if !compact}
        <div class="filters" role="group" aria-label="Montrer">
          {#each FILTERS as [k, label] (k)}<button class="filter" class:on={filter === k} aria-pressed={filter === k} onclick={() => (filter = k)}>{label}</button>{/each}
        </div>
      {/if}
      <ul>{#each ended as t (t.id)}{@render row(t)}{:else}<li class="none">Rien de ce genre parmi les dernières.</li>{/each}</ul>
    {/if}
  {/if}
  {#if show === 'active' && tasks.loaded && tasks.list.length && !waiting.length && !going.length}<p class="none">Rien qui tourne ni qui attende pour l'instant.</p>{/if}
</section>

<style>
  .tasks { width: 100%; max-width: 780px; margin: 0 auto; padding: 24px 20px; overflow-y: auto; }
  .tasks.compact { padding: 8px; }
  .tasks.embedded { padding: 0; max-width: none; overflow: visible; }
  h1 { font: 600 24px var(--title); margin: 0 0 8px; }
  .filters { display: flex; gap: 6px; flex-wrap: wrap; margin: -2px 0 10px; }
  .filter { border: 1px solid var(--line); background: var(--surface); color: var(--muted); border-radius: 999px; padding: 3px 11px; font: inherit; font-size: 13px; cursor: pointer; }
  .filter.on { background: var(--accent-soft); color: var(--accent-text); border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .none { font-size: 14px; color: var(--faint); list-style: none; }
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 18px 0 8px; display: flex; align-items: center; gap: 6px; }
  .n { background: var(--sand-2); border-radius: 999px; padding: 0 7px; font-size: 12px; color: var(--muted); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .task { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 6px; }
  .task[data-status='waiting'] { border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .head { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .title { flex: 1; min-width: 0; color: var(--ink); text-decoration: none; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .title:hover { text-decoration: underline; }
  .chip { flex: none; display: inline-flex; align-items: center; gap: 5px; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand-2); color: var(--muted); }
  .chip[data-status='running'], .chip[data-status='queued'] { background: var(--accent-soft); color: var(--accent-text); }
  .chip[data-status='waiting'] { background: var(--warn-soft); color: var(--warn); }
  .chip[data-status='done'] { background: var(--ok-soft); color: var(--ok); }
  .chip[data-status='failed'], .chip[data-status='interrupted'] { background: var(--danger-soft); color: var(--danger); }
  .live { width: 6px; height: 6px; border-radius: 50%; background: currentColor; animation: pulse 1.4s infinite; }
  @keyframes pulse { 50% { opacity: .35; } }
  .step { display: flex; flex-wrap: wrap; gap: 4px 12px; font-size: 13px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .step:empty { display: none; }
  .tool { display: inline-flex; align-items: center; gap: 5px; color: var(--muted); }
  .summary { margin: 0; font-size: 14px; color: var(--muted); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .none { color: var(--faint); font-size: 14px; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; }
  @media (max-width: 640px) { .tasks { padding: 16px 12px; } }
</style>
