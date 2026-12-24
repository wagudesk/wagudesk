<script>
  // What a release of wagudesk would put in production, in its gate
  // (wagudesk_release waits for the superadmin's yes: agent/src/
  // release_tool.rs): the commit, whether it is on main, its checks, the
  // commit in production and the commits since, what is deployed; from the
  // server (GET /api/v1/release/preview), not from the model's words. A
  // refusal (not on main, checks not green) is said before anyone answers.
  import { api } from './api.js'

  let { commit } = $props()
  let v = $state(null)
  let error = $state('')

  $effect(() => {
    const c = commit
    v = null
    error = ''
    if (typeof c !== 'string' || !c) { error = 'Commit manquant.'; return }
    api.releasePreview(c).then((x) => { if (c === commit) v = x }).catch((e) => (error = e.message))
  })

  const SHOWN = 8
  const DIR = { behind: 'retour en arrière : ce commit est plus ancien que celui en production', diverged: 'ce commit ne descend pas de celui en production', identical: 'c\'est déjà le commit en production' }
</script>

<div class="rp" data-testid="release-preview" data-ready={v ? String(!v.refusal) : ''}>
  {#if error}
    <p class="bad">Elle sera refusée : {error}</p>
  {:else if !v}
    <p class="muted">Lecture du commit et de ses tests…</p>
  {:else}
    <div class="route"><span class="lbl">Commit</span><span><a href={v.commit.url} target="_blank" rel="noopener noreferrer"><code>{v.commit.short}</code></a> {v.commit.message} <span class="gh">({v.commit.author})</span></span></div>
    <div class="route"><span class="lbl">Branche</span><span>{v.on_main ? 'sur main' : 'PAS sur main'} <span class="gh">({v.repo})</span></span></div>
    <div class="route"><span class="lbl">Tests</span><span class="checks" data-state={v.checks.state}><span class="dot"></span>{v.checks.label}{#if v.checks.items.length} ({v.checks.items.length} vérification{v.checks.items.length > 1 ? 's' : ''}){/if}</span></div>
    {#if v.checks.items.some((c) => c.state !== 'success')}
      <ul class="list">{#each v.checks.items.filter((c) => c.state !== 'success') as c, i (i)}<li><span>{c.name}</span> <span class="gh">{c.label}</span></li>{/each}</ul>
    {/if}
    <div class="route"><span class="lbl">En production</span><span>{#if v.production}<code>{v.production.short}</code> → <code>{v.commit.short}</code>{#if v.direction === 'ahead'} : {v.since_total} commit{v.since_total > 1 ? 's' : ''}{/if}{:else}inconnu (aucune mise en production par ce workflow){/if}</span></div>
    {#if DIR[v.direction]}<p class="warn">Attention : {DIR[v.direction]}.</p>{/if}
    {#if v.since.length}
      <ul class="list">
        {#each v.since.slice(0, SHOWN) as c (c.sha)}<li><code>{c.short}</code> <span class="msg">{c.message}</span></li>{/each}
        {#if v.since_total > SHOWN}<li class="more">et {v.since_total - SHOWN} autre{v.since_total - SHOWN > 1 ? 's' : ''}</li>{/if}
      </ul>
    {/if}
    <div class="route"><span class="lbl">Déployé</span><span>{v.steps.join(', ')}, dans cet ordre ; arrêt au premier échec</span></div>
    {#if v.refusal}
      <p class="bad">Elle sera refusée : {v.refusal}.</p>
    {:else}
      <p class="note">Le workflow « release » tourne sur le serveur ; la carte suivante montre son avancement.</p>
    {/if}
  {/if}
</div>

<style>
  .rp { display: grid; gap: 4px; margin: 0 0 10px; padding: 8px 10px; border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-sm); background: var(--wg-code-bg); font-size: 13px; }
  .route { display: grid; grid-template-columns: 110px minmax(0, 1fr); gap: 8px; overflow-wrap: anywhere; }
  .lbl { color: var(--wg-code-note); font-size: 12px; padding-top: 1px; }
  .gh { color: var(--faint); font-size: 12px; }
  code { font: 12px var(--mono); }
  a { color: inherit; }
  .checks { display: inline-flex; align-items: center; gap: 6px; }
  .dot { flex: none; width: 9px; height: 9px; border-radius: 50%; background: var(--faint); }
  [data-state='success'] > .dot { background: var(--wg-ok); }
  [data-state='failure'] > .dot { background: var(--danger); }
  [data-state='running'] > .dot { background: var(--accent); }
  [data-state='pending'] > .dot { background: transparent; border: 2px solid var(--faint); width: 7px; height: 7px; }
  .checks[data-state='failure'] { color: var(--danger); font-weight: 600; }
  .list { list-style: none; margin: 2px 0 2px 118px; padding: 0; display: grid; gap: 2px; }
  .list li { min-width: 0; overflow-wrap: anywhere; }
  .msg { color: var(--muted); }
  .more { color: var(--faint); font-size: 12px; }
  .note, .muted { margin: 4px 0 0; color: var(--muted); font-size: 12.5px; }
  .warn { margin: 2px 0; color: var(--danger); font-size: 12.5px; }
  .bad { margin: 4px 0 0; color: var(--danger); font-size: 13px; }
  @media (max-width: 520px) { .route { grid-template-columns: 1fr; gap: 0; } .list { margin-left: 0; } }
</style>
