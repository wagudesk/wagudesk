<script>
  // Scheduled tasks (docs/BACKGROUND.md §5, agent/src/schedule.rs): the
  // definitions are tasks/*.md in the memory (the team's, mine). For each:
  // when it runs next, its last run, « Lancer maintenant », off / on. No
  // editor (M11): a task is written by asking the assistant.
  import { onMount } from 'svelte'
  import { base } from './base.js'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  let list = $state([])
  let tz = $state('')
  let loaded = $state(false)
  let error = $state('')
  let note = $state('')
  let busy = $state('')

  async function load() {
    try {
      const r = await api.schedules()
      list = r.tasks
      tz = r.tz
      error = ''
    } catch (e) {
      error = e.message
    }
    loaded = true
  }
  onMount(() => {
    load()
    const t = setInterval(load, 30000)
    return () => clearInterval(t)
  })

  const STATUS = { queued: 'en file', running: 'en cours', waiting: 'à confirmer', done: 'finie', failed: 'échec', cancelled: 'annulée', interrupted: 'interrompue' }
  const day = (d) => new Date(d).toLocaleString('fr-CH', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })
  const key = (s) => `${s.scope}:${s.path}`

  async function run(s) {
    busy = key(s); error = ''; note = ''
    try {
      const r = await api.scheduleRun(s.scope, s.path)
      note = r.mine ? '' : `Lancée au nom de ${s.owner} : elle apparaît dans ses tâches.`
      await load()
    } catch (e) { error = e.message }
    busy = ''
  }

  async function toggle(s) {
    busy = key(s); error = ''; note = ''
    try {
      await api.scheduleEnabled(s.scope, s.path, !s.enabled)
      await load()
    } catch (e) { error = e.message }
    busy = ''
  }
</script>

{#if loaded && (list.length || error)}
  <section class="schedules">
    <h2><Icon name="clock" size={14} /> Planifiées <span class="n">{list.length}</span></h2>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if note}<p class="note">{note}</p>{/if}
    <ul>
      {#each list as s (key(s))}
        <li class="sched" class:off={!s.error && !s.enabled}>
          {#if s.error}
            <div class="head">
              <span class="chip bad">Ne tourne pas</span>
              <span class="title">{s.path}</span>
              <span class="whose">{s.scope === 'team' ? 'équipe' : 'à moi'}</span>
            </div>
            <p class="err">{s.error}</p>
          {:else}
            <div class="head">
              <span class="chip" class:on={s.enabled}>{s.enabled ? 'Active' : 'Coupée'}</span>
              <span class="title" title={s.path}>{s.title}</span>
              <span class="whose">{s.scope === 'team' ? `équipe · au nom de ${s.owner}` : 'à moi'}</span>
            </div>
            <div class="meta">
              <span><code>{s.schedule}</code></span>
              {#if s.enabled && s.next}<span>prochaine : {day(s.next)}</span>{/if}
              {#if !s.owner_member}<span class="warn">{s.owner} n'est plus dans l'équipe</span>{/if}
              {#if s.last}
                <span>
                  dernière : {day(s.last.at)}{#if s.last.status}{' · '}{STATUS[s.last.status] ?? s.last.status}{/if}
                  {#if s.last.thread}{' · '}<a href="{base}/t/{s.last.thread}">ouvrir</a>{/if}
                </span>
              {/if}
            </div>
            {#if s.last?.summary}<p class="summary">{s.last.summary}</p>{/if}
            {#if s.can_run || s.can_toggle}
              <div class="actions">
                {#if s.can_run}
                  <button class="btn ghost small" disabled={busy === key(s)} onclick={() => run(s)}><Icon name="play" size={13} /> Lancer maintenant</button>
                {/if}
                {#if s.can_toggle}
                  <button class="btn ghost small" disabled={busy === key(s)} onclick={() => toggle(s)}>{s.enabled ? 'Couper' : 'Réactiver'}</button>
                {/if}
              </div>
            {/if}
          {/if}
        </li>
      {/each}
    </ul>
    <p class="hint">Heure de l'équipe ({tz}). Pour en créer ou en changer une, demandez-le à l'assistant : « chaque lundi à 8 h, fais… ». Chaque passage utilise du crédit.</p>
  </section>
{/if}

<style>
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 18px 0 8px; display: flex; align-items: center; gap: 6px; }
  .n { background: var(--sand-2); border-radius: 999px; padding: 0 7px; font-size: 12px; color: var(--muted); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .sched { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 6px; }
  .sched.off { opacity: .75; }
  .head { display: flex; align-items: center; gap: 8px; min-width: 0; flex-wrap: wrap; }
  .title { flex: 1; min-width: 0; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .whose { font-size: 12px; color: var(--faint); }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand-2); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 12px; font-size: 13px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .meta code { font-size: 12px; }
  .warn { color: var(--warn); }
  .summary { margin: 0; font-size: 14px; color: var(--muted); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .err { margin: 0; font-size: 13px; color: var(--danger); overflow-wrap: anywhere; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .hint, .note { font-size: 13px; color: var(--faint); margin: 8px 0 0; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 8px; }
</style>
