<script>
  // « Journal » (docs/BACKLOG.md 10, agent/src/journal.rs): the sensitive
  // actions (site, mail sends and drafts, DNS, accounting, model and
  // credit, web requests), who asked, who approved, what happened. An admin
  // reads the team's, a member the actions that concern her (asked for or
  // approved by her, in her threads, in a thread shared with her, by a
  // team task she is in charge of). Filters: type, state, person, dates; in
  // the address (?vue=journal&type=…) so a link keeps them. « Exporter
  // (CSV) »: the same filters, GET /api/v1/journal.csv.
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  const KINDS = [['', 'Tous les types'], ['site', 'Site'], ['mail', 'Mail'], ['dns', 'DNS'], ['compta', 'Comptabilité'], ['llm', 'Modèle et crédit'], ['web', 'Requêtes web'], ['github', 'GitHub'], ['api', 'Accès API'], ['export', 'Exports de conversations']]
  const STATES = [['', 'Tous les états'], ['executed', 'Exécuté'], ['failed', 'Échoué'], ['unknown', 'Résultat inconnu'], ['refused', 'Refusé'], ['pending', 'En cours']]
  const STATE = { executed: 'Exécuté', failed: 'Échoué', unknown: 'Résultat inconnu', refused: 'Refusé', approved: 'Approuvé, pas encore lancé', running: 'En cours' }
  const ICON = { executed: 'check', failed: 'alert', unknown: 'info', refused: 'x', approved: 'clock', running: 'clock' }
  const KIND = Object.fromEntries(KINDS.slice(1))
  const ORIGIN = { chat: 'conversation', background: 'tâche de fond', scheduled: 'tâche planifiée', sub: 'sous-agent', procedure: 'procédure', page: 'depuis la page' }

  const q = (k) => page.url.searchParams.get(k) ?? ''
  let kind = $state(q('type'))
  let st = $state(q('etat'))
  let person = $state(q('personne'))
  let from = $state(q('du'))
  let to = $state(q('au'))

  let data = $state(null)
  let entries = $state([])
  let error = $state('')
  let busy = $state(false)

  // A local day's start, as an instant (the « au » day included).
  const dayStart = (d, plus = 0) => {
    const t = new Date(`${d}T00:00`)
    t.setDate(t.getDate() + plus)
    return t.toISOString()
  }
  function filters(before) {
    const f = {}
    if (kind) f.kind = kind
    if (st) f.state = st
    if (person) f.person = person
    if (from) f.from = dayStart(from)
    if (to) f.to = dayStart(to, 1)
    if (before) f.before = before
    return f
  }

  async function load(more = false) {
    busy = true
    error = ''
    try {
      const r = await api.journal(filters(more ? entries.at(-1)?.at : null))
      data = r
      entries = more ? [...entries, ...r.entries] : r.entries
    } catch (e) { error = e.message } finally { busy = false }
  }

  // The filters in the address, then the list again.
  function apply() {
    const p = new URLSearchParams({ vue: 'journal' })
    for (const [k, v] of [['type', kind], ['etat', st], ['personne', person], ['du', from], ['au', to]]) if (v) p.set(k, v)
    goto(`${base}/activite?${p}`, { replaceState: true, keepFocus: true, noScroll: true })
    load()
  }
  function reset() {
    kind = st = person = from = to = ''
    apply()
  }
  const filtered = $derived(!!(kind || st || person || from || to))
  // The export: the filters as they are (the server applies the same reader's rules).
  const csv = $derived(`${base}/api/v1/journal.csv?${new URLSearchParams(filters())}`)

  onMount(() => load())

  const who = (login) => {
    if (!login) return ''
    const n = data?.names?.[login]
    return n ? `${n} (${login})` : login
  }
  const date = (d) => new Date(d).toLocaleString('fr-CH', { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' })
</script>

<div class="journal">
  <p class="hint">
    Les actions sensibles de l'assistant : publications du site, envois et brouillons de mail, changements DNS, écritures comptables, modèle et crédit, requêtes web qui modifient.
    Qui a demandé, qui a approuvé, ce qui s'est passé. Ni secret ni contenu des mails. Gardé un an.
    {#if data && !data.admin}Vous voyez les actions que vous avez demandées ou approuvées, celles faites dans vos conversations, dans celles partagées avec vous (tant qu'elles le sont) et par les tâches d'équipe dont vous êtes responsable ; un admin voit celles de toute l'équipe.{/if}
  </p>

  <form class="filters" onsubmit={(e) => { e.preventDefault(); apply() }} aria-label="Filtres du journal">
    <label><span>Type</span>
      <select value={kind} onchange={(e) => { kind = e.currentTarget.value; apply() }}>{#each KINDS as [v, t] (v)}<option value={v}>{t}</option>{/each}</select>
    </label>
    <label><span>État</span>
      <select value={st} onchange={(e) => { st = e.currentTarget.value; apply() }}>{#each STATES as [v, t] (v)}<option value={v}>{t}</option>{/each}</select>
    </label>
    {#if data?.admin || data?.people?.length > 1}
      <label><span>Personne</span>
        <select value={person} onchange={(e) => { person = e.currentTarget.value; apply() }}>
          <option value="">Tout le monde</option>
          {#each data.people as p (p)}<option value={p}>{who(p)}</option>{/each}
        </select>
      </label>
    {/if}
    <label><span>Du</span><input type="date" value={from} onchange={(e) => { from = e.currentTarget.value; apply() }} /></label>
    <label><span>Au</span><input type="date" value={to} onchange={(e) => { to = e.currentTarget.value; apply() }} /></label>
    {#if filtered}<button type="button" class="btn ghost small" onclick={reset}>Effacer les filtres</button>{/if}
    <a class="btn ghost small export" href={csv} download title="Le journal filtré, en fichier CSV (tableur)"><Icon name="down" size={14} /> Exporter (CSV)</a>
  </form>

  {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
  {#if data && !entries.length}
    <p class="empty">{filtered ? 'Aucune action ne correspond à ces filtres.' : 'Aucune action sensible pour l\'instant.'}</p>
  {/if}

  <ul>
    {#each entries as e (e.id)}
      <li class="entry" data-state={e.state}>
        <span class="ic"><Icon name={ICON[e.state] ?? 'info'} size={16} /></span>
        <div class="body">
          <div class="head">
            <span class="action">{e.action}</span>
            <span class="chip" data-state={e.state}>{STATE[e.state] ?? e.state}</span>
          </div>
          {#if e.target}<div class="target">{e.target}</div>{/if}
          <dl>
            <div><dt>Date</dt><dd>{date(e.at)}</dd></div>
            <div><dt>Demandé par</dt><dd>{who(e.requester)}{#if e.origin !== 'chat'} · {ORIGIN[e.origin] ?? e.origin}{/if}</dd></div>
            <div><dt>{e.state === 'refused' ? 'Refusé par' : 'Approuvé par'}</dt><dd>{#if e.approver}{who(e.approver)}{:else if e.state === 'refused'}—{:else if e.tool === 'mail_draft'}<span class="muted">aucune confirmation (brouillon, rien n'est envoyé)</span>{:else if e.kind === 'api'}<span class="muted">automatique</span>{:else}<span class="muted">sans confirmation (règles de l'équipe)</span>{/if}</dd></div>
            <div><dt>Type</dt><dd>{KIND[e.kind] ?? e.kind}{#if e.reference}{` · ${e.reference}`}{/if}</dd></div>
          </dl>
          {#if e.detail}<div class="detail">{e.detail}</div>{/if}
          {#if e.thread}<a class="open" href="{base}/t/{e.thread}">Ouvrir la conversation{#if e.thread_title}{` « ${e.thread_title} »`}{/if}</a>{/if}
        </div>
      </li>
    {/each}
  </ul>
  {#if data?.more}
    <button class="btn ghost small more" disabled={busy} onclick={() => load(true)}>Plus ancien</button>
  {/if}
</div>

<style>
  .journal { display: grid; gap: 10px; }
  .hint { font-size: 13px; color: var(--faint); margin: 4px 0 0; }
  .filters { display: flex; flex-wrap: wrap; gap: 8px 12px; align-items: end; }
  .filters label { display: grid; gap: 3px; font-size: 12px; color: var(--muted); min-width: 0; }
  .filters select, .filters input { height: 32px; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); color: var(--ink); font: inherit; font-size: 13px; padding: 0 8px; max-width: 100%; }
  .small { height: 32px; padding: 0 10px; font-size: 13px; }
  .fail { display: flex; gap: 6px; align-items: center; color: var(--danger); font-size: 14px; }
  .empty { color: var(--muted); }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .entry { display: flex; gap: 10px; align-items: flex-start; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
  .ic { flex: none; width: 28px; height: 28px; border-radius: 50%; display: inline-flex; align-items: center; justify-content: center; background: var(--sand); color: var(--muted); }
  [data-state='executed'] .ic { background: var(--ok-soft); color: var(--ok); }
  [data-state='failed'] .ic { background: var(--danger-soft); color: var(--danger); }
  [data-state='unknown'] .ic { background: var(--warn-soft); color: var(--warn); }
  [data-state='approved'] .ic, [data-state='running'] .ic { background: var(--accent-soft); color: var(--accent-text); }
  .body { flex: 1; min-width: 0; display: grid; gap: 4px; }
  .head { display: flex; gap: 8px; align-items: baseline; justify-content: space-between; flex-wrap: wrap; }
  .action { font-weight: 600; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand-2, var(--sand)); color: var(--muted); }
  .chip[data-state='executed'] { background: var(--ok-soft); color: var(--ok); }
  .chip[data-state='failed'] { background: var(--danger-soft); color: var(--danger); }
  .chip[data-state='unknown'] { background: var(--warn-soft); color: var(--warn); }
  .chip[data-state='approved'], .chip[data-state='running'] { background: var(--accent-soft); color: var(--accent-text); }
  .target { font-size: 14px; overflow-wrap: anywhere; }
  dl { margin: 0; display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 2px 14px; font-size: 13px; }
  dl div { min-width: 0; }
  dt { display: inline; color: var(--faint); }
  dt::after { content: ' : '; }
  dd { display: inline; margin: 0; color: var(--muted); overflow-wrap: anywhere; }
  .muted { color: var(--faint); }
  .detail { font-size: 13px; color: var(--muted); background: var(--sand); border-radius: 8px; padding: 6px 8px; overflow-wrap: anywhere; }
  .open { font-size: 13px; color: var(--accent-text); }
  .more { justify-self: center; }
  .export { display: inline-flex; align-items: center; gap: 4px; text-decoration: none; margin-left: auto; }
</style>
