<script>
  // « Pull requests » (agent/src/github.rs, docs/BACKLOG.md 13): the team's
  // repositories that live on GitHub, and those on which the assistant may
  // open a pull request in draft. Every member sees them; an admin
  // authorises or withdraws one. GitHub's access itself stays on the
  // server (never shown, never given to the assistant).
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import { base } from '#lib/base.js'
  import Icon from '#lib/Icon.svelte'

  let data = $state(null)
  let error = $state('')
  let busy = $state('')

  onMount(async () => {
    try { data = await api.github() } catch (e) { error = e.message }
  })

  async function toggle(r, on) {
    busy = r.name
    error = ''
    try { data = await api.githubAllow(r.name, on) } catch (e) { error = e.message } finally { busy = '' }
  }

  const when = (t) => t ? new Date(t).toLocaleDateString('fr-CH', { day: 'numeric', month: 'long', year: 'numeric' }) : ''
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="layers" size={22} /> Pull requests</h1>
    <p class="lead">L'assistant peut proposer le travail d'une branche en ouvrant une pull request <strong>en brouillon</strong> sur GitHub, après votre accord dans la conversation. Il ne pousse jamais sur la branche principale et ne fusionne rien : la relecture et la fusion se font sur GitHub.</p>
    <p class="lead journal-link">Les pull requests ouvertes sont dans <a href="{base}/activite?vue=journal&type=github">le journal des actions sensibles</a>.</p>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data && !data.configured}
      <p class="muted">L'accès à GitHub n'est pas installé sur le serveur de l'équipe : à demander à l'opérateur wagudesk.</p>
    {:else if data}
      <section>
        <h2>Dépôts de l'équipe sur GitHub</h2>
        <p class="muted">{data.editable ? 'Autorisez ceux sur lesquels l\'assistant peut ouvrir une pull request.' : 'Seuls les admins de l\'équipe peuvent en autoriser.'}</p>
        <ul>
          {#each data.repos as r (r.name)}
            <li class:on={r.allowed}>
              <div class="what">
                <span class="name">{r.name}</span><span class="gh">{r.github}</span>
                {#if r.description}<span class="desc">{r.description}</span>{/if}
                <span class="desc">Base : <code>{r.base}</code>{#if r.protected.length > 1} · protégées : {r.protected.slice(1).join(', ')}{/if}</span>
                {#if r.allowed}<span class="by">Autorisé par {r.added_by}, le {when(r.added_at)}</span>{/if}
                {#if r.changed}<span class="warn">Ce dépôt pointe maintenant ailleurs sur GitHub : à autoriser de nouveau.</span>{/if}
              </div>
              <span class="state">{r.allowed ? 'Autorisé' : 'Non autorisé'}</span>
              {#if data.editable}
                <button class="btn {r.allowed ? 'ghost' : ''} small" disabled={!!busy} onclick={() => toggle(r, !r.allowed)}>{busy === r.name ? '…' : r.allowed ? 'Retirer' : 'Autoriser'}</button>
              {/if}
            </li>
          {:else}
            <li class="none">Aucun dépôt de l'équipe n'est sur GitHub.</li>
          {/each}
        </ul>
      </section>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 780px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 4px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  .lead:has(+ .journal-link) { margin-bottom: 6px; }
  .journal-link { font-size: 14px; }
  section { margin-bottom: 26px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  ul { list-style: none; padding: 0; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 11px 12px; border-top: 1px solid var(--line); font-size: 14px; }
  li:first-child { border-top: 0; }
  li.none { color: var(--faint); }
  .what { display: flex; flex-direction: column; gap: 2px; flex: 1 1 260px; min-width: 0; }
  .name { font-weight: 600; }
  .gh, .desc, .by { font-size: 12.5px; color: var(--muted); overflow-wrap: anywhere; }
  .gh { font-family: var(--mono); color: var(--faint); }
  .warn { font-size: 12.5px; color: var(--danger); }
  code { font: 12px var(--mono); }
  .state { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 8px; }
  li.on .state { color: var(--accent-text); background: var(--accent-soft); }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 14px; }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } }
</style>
