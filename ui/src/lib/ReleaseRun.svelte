<script>
  // A release of wagudesk (wagudesk_release, wagudesk_release_status:
  // agent/src/release_tool.rs): the workflow run as GitHub says it now
  // (GET /api/v1/release/run; « Actualiser » asks again): en file
  // d'attente, en cours (the step running), réussie, échouée (the step that
  // failed), with its link.
  import Icon from './Icon.svelte'
  import { api } from './api.js'

  let { commit, result = null } = $props()

  let v = $state(null)
  let error = $state('')
  let busy = $state(false)

  async function load() {
    busy = true
    error = ''
    try { v = await api.releaseRun(commit) } catch (e) { error = e.message } finally { busy = false }
  }
  $effect(() => { commit; load() })

  const run = $derived(v?.run)
  const headline = $derived(
    !run ? ''
    : run.state === 'queued' ? 'En attente du serveur'
    : run.state === 'in_progress' ? `En cours${run.step ? ` : ${run.step}` : ''}`
    : run.state === 'success' ? 'Réussie : wagudesk est en production à ce commit'
    : `${run.label === 'annulée' ? 'Annulée' : 'Échouée'}${run.step ? ` à l'étape « ${run.step} »` : ''}`,
  )
  // The model's answer until the page has read GitHub (the link stays).
  const fallback = $derived(/https:\/\/\S+\/actions\/runs\/\d+/.exec(result?.text || '')?.[0] ?? null)
</script>

<div class="rel" data-testid="release-card" data-state={run?.state ?? (v ? 'none' : '')}>
  <div class="head">
    <Icon name="layers" size={16} /> <span>Mise en production</span>
    {#if run}<span class="badge">{run.label}</span>{/if}
  </div>
  <div class="title">wagudesk au commit <code>{commit.slice(0, 7)}</code></div>
  {#if error}
    <p class="err">{error}</p>
  {:else if v && !run}
    <p class="hint">GitHub ne liste pas encore le workflow : « Actualiser » dans un instant.</p>
  {:else if run}
    <div class="state" data-state={run.state}>
      <span class="dot"></span>
      <strong>{headline}</strong>
    </div>
    {#if run.state === 'failure'}<p class="hint">Le déploiement s'arrête au premier échec : le résumé du workflow sur GitHub dit ce qui reste à faire.</p>{/if}
  {/if}
  <div class="actions">
    {#if run?.url || fallback}<a class="btn ghost small" href={run?.url ?? fallback} target="_blank" rel="noopener noreferrer"><Icon name="external" size={14} /> Voir sur GitHub</a>{/if}
    <button class="btn ghost small" disabled={busy} onclick={load}><Icon name="reset" size={14} /> {busy ? 'Lecture…' : 'Actualiser'}</button>
  </div>
</div>

<style>
  .rel { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); font-size: 14px; }
  .head { display: flex; align-items: center; gap: 7px; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .badge { margin-left: auto; text-transform: none; letter-spacing: 0; font-weight: 550; font-size: 12px; color: var(--muted); background: var(--sand); border-radius: 6px; padding: 1px 8px; }
  .title { margin: 6px 0 2px; font-size: 15px; font-weight: 600; color: var(--ink); }
  code { font: 13px var(--mono); }
  .state { display: flex; align-items: center; gap: 8px; margin-top: 8px; overflow-wrap: anywhere; }
  .dot { flex: none; width: 9px; height: 9px; border-radius: 50%; background: var(--faint); }
  [data-state='success'] > .dot { background: var(--wg-ok); }
  [data-state='failure'] > .dot { background: var(--danger); }
  [data-state='in_progress'] > .dot { background: var(--accent); animation: pulse 1.2s ease-in-out infinite; }
  [data-state='queued'] > .dot { background: transparent; border: 2px solid var(--faint); width: 7px; height: 7px; }
  .state[data-state='failure'] strong { color: var(--danger); }
  @keyframes pulse { 50% { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { [data-state='in_progress'] > .dot { animation: none; } }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
  .hint { margin: 6px 0 0; font-size: 12.5px; color: var(--faint); }
  .err { margin: 8px 0 0; color: var(--danger); font-size: 13px; }
</style>
