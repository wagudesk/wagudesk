<script>
  // Scheduled tasks (docs/BACKGROUND.md §5, agent/src/schedule.rs): the
  // definitions are tasks/*.md in the memory (the team's, mine). For each:
  // when it runs next, its last run, « Lancer maintenant » (refused while a
  // run of it goes on), off / on, its schedule changed (the next runs shown
  // first, in the team's time). No editor for the rest (M11): a task is
  // written by asking the assistant.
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
  // The run already going when « Lancer maintenant » was refused: its thread.
  let goingThread = $state(null)
  // The schedule being changed: its key, the draft, its next runs or why not.
  let editing = $state(null)
  let draft = $state('')
  let preview = $state({ next: [], text: '', error: '' })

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
    busy = key(s); error = ''; note = ''; goingThread = null
    try {
      const r = await api.scheduleRun(s.scope, s.path)
      note = r.mine ? '' : `Lancée au nom de ${s.owner} : elle apparaît dans ses tâches.`
      await load()
    } catch (e) {
      error = e.message
      if (e.status === 409) goingThread = e.data?.thread ?? null
    }
    busy = ''
  }

  const ACTIVE = ['queued', 'running', 'waiting']
  const going = (s) => ACTIVE.includes(s.last?.status)

  function edit(s) {
    editing = key(s)
    draft = s.schedule
    error = ''; note = ''
  }

  // The next runs of the draft, as the agent reads it (its time zone).
  let timer
  $effect(() => {
    const d = draft.trim()
    if (!editing) return
    clearTimeout(timer)
    if (!d) { preview = { next: [], error: '' }; return }
    timer = setTimeout(async () => {
      try { const r = await api.schedulePreview(d); if (draft.trim() === d) preview = { next: r.next, text: r.text, error: '' } }
      catch (e) { if (draft.trim() === d) preview = { next: [], error: e.message } }
    }, 250)
  })

  async function saveSchedule(s) {
    busy = key(s); error = ''; note = ''
    try {
      await api.scheduleSet(s.scope, s.path, draft.trim())
      editing = null
      note = `Horaire de « ${s.title} » changé : le prochain passage le suit.`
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
    {#if goingThread}<p class="note"><a href="{base}/t/{goingThread}">Ouvrir le passage en cours</a></p>{/if}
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
              {#if going(s)}<span class="chip run">En cours</span>{/if}
              <span class="title" title={s.path}>{s.title}</span>
              <span class="whose">{s.scope === 'team' ? `équipe · au nom de ${s.owner}` : 'à moi'}</span>
            </div>
            <div class="meta">
              <span class="when" title="cron : {s.schedule}">{s.schedule_text ?? s.schedule}</span>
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
            {#if editing === key(s)}
              <form class="edit" onsubmit={(e) => { e.preventDefault(); saveSchedule(s) }}>
                <label>
                  <span>Horaire (cron : minute heure jour mois jour-de-semaine)</span>
                  <!-- svelte-ignore a11y_autofocus -->
                  <input bind:value={draft} spellcheck="false" autocomplete="off" autofocus />
                </label>
                <p class="hint">Exemples : <code>0 8 * * 1</code> chaque lundi à 8 h · <code>30 17 * * mon-fri</code> en semaine à 17 h 30 · <code>0 9 1 * *</code> le 1er du mois à 9 h. Une fois par heure au plus.</p>
                {#if preview.error}<p class="err">{preview.error}</p>
                {:else if preview.next.length}<p class="preview">{#if preview.text && preview.text !== draft.trim()}« {preview.text} » ·{' '}{/if}prochains passages ({tz}) : {preview.next.join(' · ')}</p>{/if}
                <div class="actions">
                  <button class="btn small" disabled={busy === key(s) || !!preview.error || !draft.trim() || draft.trim() === s.schedule}>Enregistrer</button>
                  <button type="button" class="btn ghost small" onclick={() => (editing = null)}>Annuler</button>
                </div>
              </form>
            {:else if s.can_run || s.can_toggle}
              <div class="actions">
                {#if s.can_run}
                  <button class="btn ghost small" disabled={busy === key(s) || going(s)} title={going(s) ? 'Un passage est en cours' : ''} onclick={() => run(s)}><Icon name="play" size={13} /> Lancer maintenant</button>
                {/if}
                {#if s.can_toggle}
                  <button class="btn ghost small" disabled={busy === key(s)} onclick={() => toggle(s)}>{s.enabled ? 'Couper' : 'Réactiver'}</button>
                  <button class="btn ghost small" disabled={busy === key(s)} onclick={() => edit(s)}><Icon name="clock" size={13} /> Modifier l'horaire</button>
                {/if}
              </div>
            {/if}
          {/if}
        </li>
      {/each}
    </ul>
    <p class="hint">Heure de l'équipe ({tz}). Pour en créer une ou changer ses instructions, demandez-le à l'assistant : « chaque lundi à 8 h, fais… ». Chaque passage utilise du crédit.</p>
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
  .chip.run { background: var(--accent-soft); color: var(--accent-text); }
  .when { color: var(--muted); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 12px; font-size: 13px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .meta code { font-size: 12px; }
  .warn { color: var(--warn); }
  .summary { margin: 0; font-size: 14px; color: var(--muted); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .err { margin: 0; font-size: 13px; color: var(--danger); overflow-wrap: anywhere; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .edit { display: grid; gap: 6px; }
  .edit label { display: grid; gap: 4px; font-size: 13px; color: var(--faint); }
  .edit input { font: 14px var(--mono); padding: 6px 9px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); max-width: 320px; }
  .edit .hint { margin: 0; }
  .preview { margin: 0; font-size: 13px; color: var(--ok); font-variant-numeric: tabular-nums; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .hint, .note { font-size: 13px; color: var(--faint); margin: 8px 0 0; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 8px; }
</style>
