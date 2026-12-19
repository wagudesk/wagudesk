<script>
  // One scheduled task's page (audit 3C, agent/src/schedule.rs task_page):
  // what it does (its instructions, editable: on main for one's own and an
  // admin's, as a proposal for a member on the team's), when it runs next,
  // and every run it made (state, cost, duration, outcome, its thread).
  import { page } from '$app/state'
  import { base } from './base.js'
  import { api } from './api.js'
  import Icon from './Icon.svelte'
  import TaskShare from './TaskShare.svelte'

  const scope = $derived(page.url.searchParams.get('scope') ?? 'me')
  const path = $derived(page.url.searchParams.get('path') ?? '')
  // Another member's own task shared with me (docs/BACKLOG.md 09).
  const of = $derived(page.url.searchParams.get('of') ?? '')
  let t = $state(null)
  let error = $state('')
  let note = $state('')
  let busy = $state(false)
  let editing = $state(false)
  let draft = $state('')

  async function load() {
    try { t = await api.scheduleTask(scope, path, of); error = '' } catch (e) { error = e.message }
  }
  $effect(() => { scope; path; of; void load() })

  async function run() {
    busy = true; error = ''; note = ''
    try { await api.scheduleRun(scope, path); note = 'Lancée : elle apparaît dans l\'historique ci-dessous.'; await load() } catch (e) { error = e.message }
    busy = false
  }
  async function toggle() {
    busy = true; error = ''; note = ''
    try { await api.scheduleEnabled(scope, path, !t.enabled); await load() } catch (e) { error = e.message }
    busy = false
  }
  function edit() { draft = t.body; editing = true; note = '' }
  async function saveBody() {
    busy = true; error = ''; note = ''
    try {
      const r = await api.scheduleBody(scope, path, draft, t.commit)
      note = r.proposal ? 'Proposé aux admins : la tâche changera quand une admin l\'acceptera (page « Mémoire »).' : 'Instructions enregistrées : le prochain passage les suit.'
      editing = false
      await load()
    } catch (e) { error = e.message }
    busy = false
  }

  const STATUS = { queued: 'en file', running: 'en cours', waiting: 'à confirmer', done: 'finie', failed: 'échec', cancelled: 'annulée', interrupted: 'interrompue' }
  const TRIGGER = { schedule: 'prévu', manual: 'à la main', mqtt: 'message d\'un appareil' }
  const money = (n) => (n > 0.0005 ? `${n.toFixed(3).replace('.', ',')} $` : '—')
  // Rounded first, then split (119.6 s: « 2 min 00 », not « 1 min 60 »).
  const dur = (x) => {
    if (x == null) return '—'
    const s = Math.round(x)
    return s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, '0')}` : `${Math.floor(s / 3600)} h ${String(Math.floor(s / 60) % 60).padStart(2, '0')}`
  }
  const total = $derived((t?.runs ?? []).reduce((a, r) => a + (r.cost || 0), 0))
</script>

<section class="tpage">
  <a class="back" href="{base}/activite?vue=planifiees"><Icon name="chevron" size={12} /> Planifiées</a>
  {#if error && !t}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
  {#if t?.error}
    <h1>{t.path}</h1>
    <p class="fail">Ne tourne pas : {t.error}</p>
  {:else if t}
    <header>
      <h1>{t.title}</h1>
      <div class="meta">
        <span class="chip" class:on={t.enabled && !t.passed}>{t.passed ? 'Passée' : t.enabled ? 'Active' : 'Coupée'}</span>
        <span title={t.schedule}>{t.schedule_text} <span class="zone">({t.tz})</span></span>
        {#if t.model}<span class="mdl" class:gone={!t.model.allowed} title={t.model.allowed ? 'Le modèle choisi pour cette tâche' : 'Ce modèle n\'est plus parmi ceux de l\'équipe : la tâche tourne avec le modèle de l\'équipe'}>· modèle {t.model.label}{t.model.allowed ? '' : ' (plus disponible : modèle de l\'équipe)'}</span>{/if}
        <span>· {t.scope === 'team' ? `équipe, au nom de ${t.owner}` : t.of ? `à ${t.sharing?.owner_name ?? t.of}` : 'à moi'}</span>
        <code>{t.path}</code>
      </div>
      <div class="actions">
        {#if t.can_run}<button class="btn small" disabled={busy} onclick={run}><Icon name="play" size={13} /> Lancer maintenant</button>{/if}
        {#if t.can_toggle}<button class="btn ghost small" disabled={busy} onclick={toggle}>{t.enabled ? 'Couper' : 'Réactiver'}</button>{/if}
      </div>
      {#if error}<p class="fail">{error}</p>{/if}
      {#if note}<p class="note">{note}</p>{/if}
    </header>

    <TaskShare {t} onchange={load} />

    <div class="cols">
      <div class="box">
        <div class="bhead"><h2>Ce qu'elle fait</h2>{#if !editing && t.edit !== 'none'}<button class="link" onclick={edit}>{t.edit === 'proposal' ? 'Proposer une modification' : 'Modifier'}</button>{/if}</div>
        {#if editing}
          <label for="task-body" class="lbl">Instructions données à l'assistant à chaque passage</label>
          <textarea id="task-body" bind:value={draft} rows="10"></textarea>
          <div class="actions">
            <button class="btn small" disabled={busy || !draft.trim() || draft.trim() === t.body} onclick={saveBody}>{t.edit === 'proposal' ? 'Proposer' : 'Enregistrer'}</button>
            <button class="btn ghost small" onclick={() => (editing = false)}>Annuler</button>
          </div>
          {#if t.edit === 'proposal'}<p class="hint">Une tâche de l'équipe change quand une admin accepte la proposition.</p>{/if}
        {:else}
          <div class="body">{t.body}</div>
        {/if}
      </div>
      <div class="box">
        <h2>{t.event?.startsWith('mqtt:') ? 'Quand elle se lance' : t.once ? 'Passage prévu' : 'Prochains passages'}</h2>
        {#if t.event?.startsWith('mqtt:')}
          <p class="hint mqtt">À chaque message d'un appareil sur le sujet <code>{t.event.slice(5)}</code>{t.payload?.length ? ` dont le contenu est ${t.payload.map((p) => `« ${p} »`).join(' ou ')}` : ''}{t.cooldown_s ? `, au plus une fois toutes les ${Math.ceil(t.cooldown_s / 60)} min` : ''}. {t.action === 'assistant' ? 'L\'assistant fait alors la tâche (chaque passage utilise du crédit) ; le message reçu lui est donné comme une donnée, jamais comme une consigne.' : 'Wagudesk envoie alors la notification ci-contre à la personne responsable, sans l\'assistant ni crédit.'} Rien n'est jamais envoyé aux appareils.</p>
        {:else if t.next.length}
          <ul class="next">{#each t.next as n (n.at)}<li>{n.text}</li>{/each}</ul>
          <p class="hint">Heure locale de {t.tz}{t.tz_set ? '' : ' (celle de l\'équipe)'}. {t.once ? 'Une seule fois : elle reste ensuite dans l\'historique.' : ''} Chaque passage utilise du crédit.</p>
        {:else if t.passed}<p class="hint">Une seule fois, c'est passé : son passage est dans l'historique ci-dessous (une date manquée de plus de 10 minutes, serveur arrêté, n'est pas rattrapée).</p>
        {:else}<p class="hint">{t.enabled ? 'Aucun dans les 5 prochaines années.' : 'Coupée : aucun passage prévu.'}</p>{/if}
        {#if t.notes?.length}
          <ul class="notes" aria-label="Changements d'heure">{#each t.notes as n (n)}<li>{n}</li>{/each}</ul>
        {/if}
      </div>
    </div>

    <div class="box">
      <div class="bhead"><h2>Passages <span class="n">{t.runs.length}</span></h2>{#if t.runs.length}<span class="hint">Coût total : {money(total)}</span>{/if}</div>
      {#if !t.history}
        <p class="hint">L'historique est visible de la personne au nom de qui elle tourne et des admins.</p>
      {:else if !t.runs.length}
        <p class="hint">Pas encore passée.</p>
      {:else}
        <div class="tablewrap">
          <table>
            <thead><tr><th>Quand</th><th>Lancée</th><th>État</th><th>Durée</th><th>Coût</th><th>Modèle</th><th>Résultat</th></tr></thead>
            <tbody>
              {#each t.runs as r, i (i)}
                <tr>
                  <td class="num">{r.at_text}</td>
                  <td>{TRIGGER[r.trigger] ?? r.trigger}</td>
                  <td><span class="st" data-s={r.status}>{STATUS[r.status] ?? r.status ?? '—'}</span></td>
                  <td class="num">{dur(r.seconds)}</td>
                  <td class="num">{money(r.cost)}</td>
                  <td class="mcell">{r.model || '—'}</td>
                  <td class="sum">{#if r.thread}<a href="{base}/t/{r.thread}">{r.summary || 'ouvrir'}</a>{:else}{r.summary || '—'}{/if}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>
  {:else if !error}
    <p class="hint">Chargement…</p>
  {/if}
</section>

<style>
  .tpage { width: 100%; max-width: 900px; margin: 0 auto; padding: 24px 20px; overflow-y: auto; display: grid; gap: 14px; align-content: start; }
  .back { display: inline-flex; align-items: center; gap: 4px; font-size: 13px; color: var(--muted); text-decoration: none; }
  .back :global(svg) { transform: rotate(180deg); }
  header { display: grid; gap: 8px; }
  h1 { font: 600 24px var(--title); margin: 0; }
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 0; }
  .meta { display: flex; flex-wrap: wrap; gap: 6px 10px; align-items: center; color: var(--muted); font-size: 14px; }
  .meta code { font-size: 12px; color: var(--faint); }
  .chip { font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .small { height: 30px; padding: 0 12px; font-size: 13px; }
  .cols { display: grid; grid-template-columns: minmax(0, 3fr) minmax(0, 2fr); gap: 14px; }
  .box { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 12px 14px; display: grid; gap: 8px; align-content: start; min-width: 0; }
  .bhead { display: flex; justify-content: space-between; align-items: baseline; gap: 10px; }
  .link { border: 0; background: none; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; padding: 0; }
  .body { white-space: pre-wrap; overflow-wrap: anywhere; font-size: 14px; }
  .lbl { font-size: 13px; color: var(--faint); }
  textarea { width: 100%; font: 14px/1.5 var(--sans, inherit); padding: 8px 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--paper); color: var(--ink); resize: vertical; }
  .next { margin: 0; padding-left: 18px; display: grid; gap: 4px; font-variant-numeric: tabular-nums; }
  .hint { margin: 0; font-size: 13px; color: var(--faint); }
  .notes { margin: 0; padding-left: 18px; display: grid; gap: 2px; font-size: 13px; color: var(--warn); }
  .zone { color: var(--faint); }
  .mdl.gone { color: var(--warn); }
  .mcell { color: var(--muted); min-width: 90px; }
  .note { margin: 0; font-size: 13px; color: var(--ok); }
  .fail { margin: 0; color: var(--danger); font-size: 14px; }
  .n { background: var(--sand); border-radius: 999px; padding: 0 7px; font-size: 12px; color: var(--muted); }
  .tablewrap { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { text-align: left; padding: 7px 8px; border-bottom: 1px solid var(--line); vertical-align: top; }
  th { font-size: 12px; color: var(--faint); font-weight: 600; }
  .num { font-variant-numeric: tabular-nums; white-space: nowrap; }
  .sum { max-width: 320px; overflow-wrap: anywhere; }
  .st { font-weight: 600; }
  .st[data-s='done'] { color: var(--ok); }
  .st[data-s='failed'], .st[data-s='interrupted'] { color: var(--danger); }
  .st[data-s='waiting'] { color: var(--warn); }
  @media (max-width: 720px) { .cols { grid-template-columns: minmax(0, 1fr); } }
</style>
