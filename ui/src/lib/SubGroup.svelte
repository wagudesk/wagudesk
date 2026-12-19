<script>
  // The sub-agents one answer started (task_start, agent/src/subtasks.rs),
  // in one card: how many, how far, and per sub-agent its state, what it
  // is doing now, its cost and a link to its conversation. Its wait and
  // status calls (task_wait, task_status, task_cancel) fold into it.
  // States live from the member's events (tasks.svelte.js).
  import { base } from './base.js'
  import { tasks } from './tasks.svelte.js'
  import { app } from './state.svelte.js'
  import { subAgentId, toolLabel } from './tools.js'
  import PanicDot from './PanicDot.svelte'
  import Icon from './Icon.svelte'

  /** calls: [{ call, result }] — the answer's task_start calls, in order. */
  let { calls = [] } = $props()

  const STATUS = { queued: 'en file', running: 'en cours', waiting: 'attend ta confirmation', done: 'fini', failed: 'échec', cancelled: 'arrêté', interrupted: 'interrompu' }
  const rows = $derived(calls.map(({ call, result }) => {
    const id = subAgentId(result)
    const t = id ? tasks.list.find((x) => x.id === id) : null
    const refused = result && !result.ok
    return {
      key: call.id, id, title: call.args?.title ?? 'Sous-agent',
      status: refused ? 'refused' : !result ? 'starting' : t?.status ?? null,
      reason: refused ? String(result.text || '').split('\n')[0] : '',
      tool: t?.status === 'running' && t?.run?.tool ? toolLabel(t.run.tool).label : '',
      cost: t?.run?.usage?.cost > 0.0005 ? `${t.run.usage.cost.toFixed(3).replace('.', ',')} $` : '',
      model: t?.run?.model ?? '',
      summary: t && !['running', 'queued'].includes(t.status) ? t.summary : '',
    }
  }))
  const started = $derived(rows.filter((r) => r.status !== 'refused'))
  const count = (s) => started.filter((r) => s.includes(r.status)).length
  const ended = $derived(count(['done', 'failed', 'cancelled', 'interrupted']))
  const going = $derived(count(['running', 'queued', 'starting', null]))
  const waiting = $derived(count(['waiting']))
</script>

<div class="subgroup">
  <div class="head">
    {#if going}<PanicDot size={18} label="Sous-agents au travail" />{:else}<Icon name="layers" size={15} />{/if}
    <strong>{started.length} sous-agent{started.length > 1 ? 's' : ''}</strong>
    <span class="sum">
      {#if ended}{ended} terminé{ended > 1 ? 's' : ''}{/if}{#if going}{ended ? ' · ' : ''}{going} en cours{/if}{#if waiting}{ended || going ? ' · ' : ''}<span class="warn">{waiting} attend{waiting > 1 ? 'ent' : ''} ta confirmation</span>{/if}
    </span>
  </div>
  {#if started.length}
    <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax={started.length} aria-valuenow={ended} aria-label="Sous-agents finis"><span style="width: {started.length ? (ended / started.length) * 100 : 0}%"></span></div>
  {/if}
  <ul>
    {#each rows as r (r.key)}
      <li class:refused={r.status === 'refused'}>
        <div class="row">
          <span class="title">{r.title}</span>
          {#if r.status === 'refused'}<span class="chip bad">pas lancé</span>
          {:else if r.status === 'starting'}<span class="chip">démarre</span>
          {:else if r.status}<span class="chip" class:on={r.status === 'done'} class:bad={r.status === 'failed'} class:warn={r.status === 'waiting'}>{STATUS[r.status] ?? r.status}</span>{/if}
          {#if r.model}<span class="cost model" title="Modèle utilisé">{r.model}</span>{/if}
          {#if r.cost}<span class="cost">{r.cost}</span>{/if}
          {#if r.id}<a href="{base}/t/{r.id}" onclick={(e) => { if (window.innerWidth >= 900 && !(e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0)) { e.preventDefault(); app.peek = r.id } }} title="Ouvrir à côté (plein écran sur un petit écran)">ouvrir</a>{/if}
        </div>
        {#if r.reason}<p class="line bad">{r.reason}</p>
        {:else if r.tool}<p class="line">{r.tool}…</p>
        {:else if r.summary}<p class="line">{r.summary}</p>{/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .subgroup { margin: 6px 0; padding: 10px 12px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); display: grid; gap: 8px; font-size: 14px; }
  .head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; color: var(--muted); }
  .head strong { color: var(--ink); }
  .sum { font-size: 13px; }
  .warn { color: var(--warn); }
  .bar { height: 4px; border-radius: 2px; background: var(--sand); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--ok); transition: width .3s; }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  li { display: grid; gap: 2px; padding-top: 6px; border-top: 1px solid var(--line); }
  li:first-child { border-top: 0; padding-top: 0; }
  .row { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .title { flex: 1; min-width: 0; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .chip.warn { background: var(--warn-soft); color: var(--warn); }
  .cost { flex: none; font-size: 12px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .cost.model { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  a { flex: none; font-size: 13px; }
  .line { margin: 0; font-size: 13px; color: var(--faint); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .line.bad { color: var(--danger); }
  @media (prefers-reduced-motion: reduce) { .bar span { transition: none; } }
</style>
