<script>
  // Scheduled tasks (docs/BACKGROUND.md §5, agent/src/schedule.rs): the
  // definitions are tasks/*.md in the memory (the team's, mine). For each:
  // when it runs next, its last run, « Lancer maintenant » (refused while a
  // run of it goes on), off / on, its schedule changed (the next runs shown
  // first, in its time zone, with the clock changes it meets): recurring,
  // or « Une seule fois » (a local date and time), and its zone. No editor
  // for the rest (M11): a task is written by asking the assistant.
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
  let preview = $state({ next: [], text: '', notes: [], tz: '', error: '' })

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
  // A time in a zone (the team's, or the task's), never the browser's:
  // « prochaine » and « dernière » read like the schedule next to them (#43).
  const day = (d, zone) => {
    const o = { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }
    try { return new Date(d).toLocaleString('fr-CH', { ...o, timeZone: zone || undefined }) } catch { return new Date(d).toLocaleString('fr-CH', o) }
  }
  /** In the team's zone, or in the task's own, then said. */
  const dayOf = (s, d) => (s.tz && s.tz !== tz ? `${day(d, s.tz)} (${s.tz})` : day(d, tz))
  const key = (s) => `${s.scope}:${s.of ?? ''}:${s.path}`
  // Its page (`of`: another member's own task shared with me, docs/BACKLOG.md 09).
  const pageOf = (s) => `${base}/activite/tache?${new URLSearchParams({ scope: s.scope, path: s.path, ...(s.of ? { of: s.of } : {}) })}`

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

  // The schedule picked without cron: how often, at what time, which days;
  // « avancé » is the cron itself. The cron (`draft`) is what is saved; for
  // « Une seule fois », the local date and time (`at`). Both in `zone`.
  const DAYS = [[1, 'lun'], [2, 'mar'], [3, 'mer'], [4, 'jeu'], [5, 'ven'], [6, 'sam'], [0, 'dim']]
  let mode = $state('daily') // once | hourly | daily | weekdays | weekly | monthly | advanced
  let time = $state('08:00')
  let onceDate = $state('')
  let zone = $state('')
  const ZONES = (() => { try { return Intl.supportedValuesOf('timeZone') } catch { return [] } })()
  const zones = $derived([...new Set([tz, zone, ...ZONES].filter(Boolean))])
  const tomorrow = () => { const d = new Date(Date.now() + 86400000); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}` }
  /** What is previewed and saved: {schedule, tz} or {at, tz}. */
  const whenOf = () => (mode === 'once' ? { at: `${onceDate} ${time}`, tz: zone } : { schedule: draft.trim(), tz: zone })
  const filled = () => (mode === 'once' ? !!onceDate && !!time : !!draft.trim())
  const original = (s) => JSON.stringify(s.at ? { at: s.at, tz: s.tz } : { schedule: s.schedule, tz: s.tz })
  let minute = $state(0)
  let days = $state([1])
  let dom = $state(1)
  const pad = (n) => String(n).padStart(2, '0')
  const DAY_NAMES = { sun: 0, mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6 }

  /** A cron in one of the picker's shapes, else « avancé ». */
  function fromCron(c) {
    const f = c.trim().split(/\s+/)
    const at = (m, h) => { time = `${pad(+h)}:${pad(+m)}` }
    if (f.length !== 5 || !/^\d+$/.test(f[0])) return 'advanced'
    if (f[1] === '*' && f[2] === '*' && f[3] === '*' && f[4] === '*') { minute = +f[0]; return 'hourly' }
    if (!/^\d+$/.test(f[1]) || f[3] !== '*') return 'advanced'
    at(f[0], f[1])
    if (f[2] === '*' && f[4] === '*') return 'daily'
    if (f[2] === '*' && /^(1-5|mon-fri)$/i.test(f[4])) return 'weekdays'
    if (f[2] === '*' && /^[0-7a-z,]+$/i.test(f[4])) {
      const d = f[4].toLowerCase().split(',').map((x) => (x in DAY_NAMES ? DAY_NAMES[x] : +x % 7))
      if (d.some((x) => Number.isNaN(x))) return 'advanced'
      days = [...new Set(d)]
      return 'weekly'
    }
    if (/^\d+$/.test(f[2]) && f[4] === '*') { dom = +f[2]; return 'monthly' }
    return 'advanced'
  }

  function toCron() {
    const [h, m] = time.split(':').map((x) => +x || 0)
    switch (mode) {
      case 'hourly': return `${Math.min(59, Math.max(0, +minute || 0))} * * * *`
      case 'daily': return `${m} ${h} * * *`
      case 'weekdays': return `${m} ${h} * * 1-5`
      case 'weekly': return `${m} ${h} * * ${[...days].sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7)).join(',') || '1'}`
      case 'monthly': return `${m} ${h} ${Math.min(31, Math.max(1, +dom || 1))} * *`
      default: return draft
    }
  }
  $effect(() => { if (editing && mode !== 'advanced' && mode !== 'once') draft = toCron() })

  function edit(s) {
    editing = key(s)
    zone = s.tz || tz
    if (s.at) {
      ;[onceDate, time] = s.at.split(' ')
      draft = ''
      mode = 'once'
    } else {
      onceDate = tomorrow()
      draft = s.schedule
      mode = fromCron(s.schedule)
    }
    error = ''; note = ''
  }

  function toggleDay(d) {
    days = days.includes(d) ? days.filter((x) => x !== d) : [...days, d]
  }

  // The next runs of the draft, as the agent reads it (in the zone picked),
  // the clock changes it meets; or why not (a local time skipped or
  // repeated by a clock change, a date gone).
  let timer
  $effect(() => {
    const w = whenOf()
    const k = JSON.stringify(w)
    if (!editing) return
    clearTimeout(timer)
    if (!filled()) { preview = { next: [], notes: [], error: '' }; return }
    timer = setTimeout(async () => {
      try { const r = await api.schedulePreview(w); if (JSON.stringify(whenOf()) === k) preview = { next: r.next, text: r.text, notes: r.notes ?? [], tz: r.tz, error: '' } }
      catch (e) { if (JSON.stringify(whenOf()) === k) preview = { next: [], notes: [], error: e.message } }
    }, 250)
  })

  async function saveSchedule(s) {
    busy = key(s); error = ''; note = ''
    try {
      await api.scheduleSet(s.scope, s.path, whenOf())
      editing = null
      note = mode === 'once' ? `« ${s.title} » tournera ${preview.text} (${zone}).` : `Horaire de « ${s.title} » changé : le prochain passage le suit.`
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
              <span class="chip" class:on={s.enabled && !s.passed}>{s.passed ? 'Passée' : s.enabled ? 'Active' : 'Coupée'}</span>
              {#if going(s)}<span class="chip run">En cours</span>{/if}
              <a class="title" title={s.path} href={pageOf(s)}>{s.title}</a>
              <span class="whose">{s.scope === 'team' ? `équipe · au nom de ${s.owner}` : s.of ? `à ${s.shared?.by_name ?? s.of}` : 'à moi'}</span>
              {#if s.shared}<span class="whose shared" title="Partagée avec vous"><Icon name="users" size={12} /> partagée par {s.shared.by_name} · {s.shared.role === 'write' ? 'participation' : 'lecture'}</span>{/if}
            </div>
            <div class="meta">
              <span class="when" title={s.schedule ? `cron : ${s.schedule}` : s.at ? `at : ${s.at}` : `event : ${s.event}`}>{s.schedule_text ?? s.schedule}{#if s.tz && s.tz !== tz}{' '}<span class="zone">({s.tz})</span>{/if}</span>
              {#if s.enabled && s.next}<span>prochaine : {s.tz && s.tz !== tz ? `${s.next_text} (${s.tz})` : day(s.next, tz)}</span>{/if}
              {#if !s.owner_member}<span class="warn">{s.owner} n'est plus dans l'équipe</span>{/if}
              {#if s.last}
                <span>
                  dernière : {dayOf(s, s.last.at)}{#if s.last.status}{' · '}{STATUS[s.last.status] ?? s.last.status}{/if}
                  {#if s.last.thread}{' · '}<a href="{base}/t/{s.last.thread}">ouvrir</a>{/if}
                </span>
              {/if}
            </div>
            {#if s.last?.summary}<p class="summary">{s.last.summary}</p>{/if}
            {#if editing === key(s)}
              <form class="edit" onsubmit={(e) => { e.preventDefault(); saveSchedule(s) }}>
                <div class="picker">
                  <label class="field"><span>Quand</span>
                    <select bind:value={mode} id="sched-mode-{key(s)}">
                      <option value="once">Une seule fois</option>
                      <option value="daily">Tous les jours</option>
                      <option value="weekdays">Du lundi au vendredi</option>
                      <option value="weekly">Certains jours</option>
                      <option value="monthly">Une fois par mois</option>
                      <option value="hourly">Toutes les heures</option>
                      <option value="advanced">Avancé (cron)</option>
                    </select>
                  </label>
                  {#if mode === 'once'}
                    <label class="field"><span>Le</span><input type="date" bind:value={onceDate} id="sched-date-{key(s)}" /></label>
                  {/if}
                  {#if mode === 'hourly'}
                    <label class="field"><span>À la minute</span><input type="number" min="0" max="59" bind:value={minute} id="sched-min-{key(s)}" /></label>
                  {:else if mode !== 'advanced'}
                    <label class="field"><span>À</span><input type="time" bind:value={time} id="sched-time-{key(s)}" /></label>
                  {/if}
                  {#if mode === 'monthly'}
                    <label class="field"><span>Le</span><input type="number" min="1" max="31" bind:value={dom} id="sched-dom-{key(s)}" /></label>
                  {/if}
                  <label class="field"><span>Fuseau horaire</span>
                    <select bind:value={zone} id="sched-tz-{key(s)}" class="tz">
                      {#each zones as z (z)}<option value={z}>{z}{z === tz ? ' (équipe)' : ''}</option>{/each}
                    </select>
                  </label>
                </div>
                {#if mode === 'weekly'}
                  <div class="days" role="group" aria-label="Jours">
                    {#each DAYS as [d, name] (d)}<button type="button" class="day" class:on={days.includes(d)} aria-pressed={days.includes(d)} onclick={() => toggleDay(d)}>{name}</button>{/each}
                  </div>
                {/if}
                {#if mode === 'advanced'}
                  <label>
                    <span>Horaire (cron : minute heure jour mois jour-de-semaine)</span>
                    <!-- svelte-ignore a11y_autofocus -->
                    <input bind:value={draft} spellcheck="false" autocomplete="off" autofocus id="sched-cron-{key(s)}" />
                  </label>
                  <p class="hint">Exemples : <code>0 8 * * 1</code> chaque lundi à 8 h · <code>30 17 * * mon-fri</code> en semaine à 17 h 30 · <code>0 9 1 * *</code> le 1er du mois à 9 h. Une fois par heure au plus.</p>
                {/if}
                {#if preview.error}<p class="err">{preview.error}</p>
                {:else if preview.next.length && mode === 'once'}<p class="preview">« {preview.text} » · heure locale de {preview.tz}</p>
                {:else if preview.next.length}<p class="preview">{#if preview.text && preview.text !== draft.trim()}« {preview.text} » ·{' '}{/if}prochains passages ({preview.tz}) : {preview.next.join(' · ')}</p>{/if}
                {#if !preview.error && preview.notes?.length}
                  <ul class="notes" aria-label="Changements d'heure">{#each preview.notes as n (n)}<li><Icon name="alert" size={12} /> {n}</li>{/each}</ul>
                {/if}
                <div class="actions">
                  <button class="btn small" disabled={busy === key(s) || !!preview.error || !filled() || JSON.stringify(whenOf()) === original(s)}>Enregistrer</button>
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
                  {#if !s.event?.startsWith('mqtt:')}<button class="btn ghost small" disabled={busy === key(s)} onclick={() => edit(s)}><Icon name="clock" size={13} /> Modifier l'horaire</button>{/if}
                {/if}
              </div>
            {/if}
          {/if}
        </li>
      {/each}
    </ul>
    <p class="hint">Heure de l'équipe ({tz}), sauf fuseau indiqué. Pour en créer une ou changer ses instructions, demandez-le à l'assistant : « chaque lundi à 8 h, fais… », « vendredi à 9 h, une seule fois… ». Chaque passage utilise du crédit.</p>
  </section>
{/if}

<style>
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 18px 0 8px; display: flex; align-items: center; gap: 6px; }
  .n { background: var(--sand-2); border-radius: 999px; padding: 0 7px; font-size: 12px; color: var(--muted); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .sched { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 6px; }
  .sched.off { opacity: .75; }
  .head { display: flex; align-items: center; gap: 8px; min-width: 0; flex-wrap: wrap; }
  .title { flex: 1; min-width: 0; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); text-decoration: none; }
  a.title:hover { text-decoration: underline; }
  .whose { font-size: 12px; color: var(--faint); }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand-2); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .chip.run { background: var(--accent-soft); color: var(--accent-text); }
  .when { color: var(--muted); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 12px; font-size: 13px; color: var(--faint); font-variant-numeric: tabular-nums; }
  .warn { color: var(--warn); }
  .summary { margin: 0; font-size: 14px; color: var(--muted); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .err { margin: 0; font-size: 13px; color: var(--danger); overflow-wrap: anywhere; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .edit { display: grid; gap: 6px; }
  .edit label { display: grid; gap: 4px; font-size: 13px; color: var(--faint); }
  .edit input { font: 14px var(--mono); padding: 6px 9px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); max-width: 320px; }
  .edit .hint { margin: 0; }
  .picker { display: flex; flex-wrap: wrap; gap: 10px; align-items: end; }
  .field { display: grid; gap: 4px; font-size: 13px; color: var(--faint); }
  .field select, .field input { font: 14px var(--sans, inherit); padding: 6px 9px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); }
  .field input[type=number] { width: 80px; }
  .days { display: flex; flex-wrap: wrap; gap: 6px; }
  .day { border: 1px solid var(--line); background: var(--paper); color: var(--muted); border-radius: 999px; padding: 4px 11px; font: inherit; font-size: 13px; cursor: pointer; }
  .day.on { background: var(--accent-soft); color: var(--accent-text); border-color: color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .preview { margin: 0; font-size: 13px; color: var(--ok); font-variant-numeric: tabular-nums; }
  .notes { margin: 0; padding: 0; list-style: none; display: grid; gap: 2px; font-size: 13px; color: var(--warn); }
  .notes li { display: flex; gap: 6px; align-items: baseline; }
  .zone { color: var(--faint); }
  .field select.tz { max-width: 220px; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .hint, .note { font-size: 13px; color: var(--faint); margin: 8px 0 0; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 8px; }
</style>
