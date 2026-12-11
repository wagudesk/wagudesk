<script>
  // A sub-agent the assistant started (task_start, agent/src/subtasks.rs):
  // a card under the message, with its state live from the member's events
  // (tasks.svelte.js) and a link to its own conversation. Refused, or not
  // yet answered: an ordinary tool line.
  import Icon from './Icon.svelte'
  import Tool from './Tool.svelte'
  import PanicDot from './PanicDot.svelte'
  import { base } from './base.js'
  import { tasks } from './tasks.svelte.js'
  import { subAgentId } from './tools.js'

  let { call, result = null, live = false } = $props()

  const id = $derived(subAgentId(result))
  const task = $derived(id ? tasks.list.find((t) => t.id === id) : null)
  // Not in the list (an old one): no state shown.
  const status = $derived(task?.status ?? null)
  const STATUS = { queued: 'en file', running: 'en cours', waiting: 'attend ta confirmation', done: 'fini', failed: 'échec', cancelled: 'arrêté', interrupted: 'interrompu' }
</script>

{#if !id}
  <Tool {call} {result} {live} />
{:else}
  <div class="sub" class:waiting={status === 'waiting'}>
    <div class="head">
      {#if status === 'running' || status === 'queued'}<PanicDot size={18} label="Sous-agent au travail" />{:else}<Icon name="layers" size={15} />{/if}
      <span class="title">{call.args?.title ?? 'Sous-agent'}</span>
      {#if status}<span class="chip" class:on={status === 'done'} class:bad={status === 'failed'} class:warn={status === 'waiting'}>{STATUS[status] ?? status}</span>{/if}
      <a href="{base}/t/{id}">ouvrir</a>
    </div>
    {#if task?.summary && status !== 'running'}<p class="summary">{task.summary}</p>{/if}
  </div>
{/if}

<style>
  .sub { margin: 6px 0; padding: 9px 12px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); font-size: 14px; display: grid; gap: 4px; }
  .sub.waiting { border-color: color-mix(in srgb, var(--warn) 50%, transparent); }
  .head { display: flex; align-items: center; gap: 8px; min-width: 0; color: var(--muted); }
  .title { flex: 1; min-width: 0; font-weight: 550; color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .chip.warn { background: var(--warn-soft); color: var(--warn); }
  a { flex: none; font-size: 13px; }
  .summary { margin: 0; font-size: 13px; color: var(--faint); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
</style>
