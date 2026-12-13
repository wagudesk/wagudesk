<script>
  // What a pull request would propose, in its gate (github_pr_open waits
  // for the user's yes: agent/src/github.rs, docs/BACKLOG.md 13): the
  // repository, the branch and the base, the files it changes and its
  // commits, from the server (GET /api/v1/github/pr), not from the model's
  // words. A refusal (repository not authorised, the base as head…) is
  // said here before anyone answers.
  import { api } from './api.js'

  let { repo, branch } = $props()
  let v = $state(null)
  let error = $state('')

  $effect(() => {
    const [r, b] = [repo, branch]
    v = null
    error = ''
    if (typeof r !== 'string' || typeof b !== 'string') { error = 'Dépôt ou branche manquant.'; return }
    api.githubPr(r, b).then((x) => { if (r === repo && b === branch) v = x }).catch((e) => (error = e.message))
  })

  const SHOWN = 8
  const ST = { A: 'ajouté', M: 'modifié', D: 'supprimé', R: 'renommé' }
</script>

<div class="prp" data-testid="pr-preview">
  {#if error}
    <p class="bad">Elle sera refusée : {error}</p>
  {:else if !v}
    <p class="muted">Lecture des changements…</p>
  {:else}
    <div class="route"><span class="lbl">Dépôt</span><span>{v.repo} <span class="gh">({v.github})</span></span></div>
    <div class="route"><span class="lbl">Branche</span><span><code>{v.head}</code> → <code>{v.base}</code> <span class="gh">(base, jamais modifiée ici)</span></span></div>
    <div class="route"><span class="lbl">Changements</span><span>{v.files_total} fichier{v.files_total > 1 ? 's' : ''}{v.commits.length ? `, ${v.commits.length} commit${v.commits.length > 1 ? 's' : ''}` : ''}</span></div>
    {#if v.files.length}
      <ul class="files">
        {#each v.files.slice(0, SHOWN) as f (f.path)}<li><span class="st" data-st={f.status[0]} title={ST[f.status[0]] ?? f.status}>{f.status[0]}</span><span class="path">{f.path}</span></li>{/each}
        {#if v.files_total > SHOWN}<li class="more">et {v.files_total - SHOWN} autre{v.files_total - SHOWN > 1 ? 's' : ''}</li>{/if}
      </ul>
    {:else}
      <p class="bad">Cette branche ne change rien par rapport à {v.base} : GitHub refusera la pull request.</p>
    {/if}
    {#if v.pr?.state === 'open'}
      <p class="note">Une pull request est déjà ouverte depuis cette branche (#{v.pr.number}) : elle sera retrouvée, pas ouverte une seconde fois.</p>
    {:else}
      <p class="note">Elle sera ouverte en brouillon. Rien n'est fusionné : la relecture et la fusion se font sur GitHub.</p>
    {/if}
  {/if}
</div>

<style>
  .prp { display: grid; gap: 4px; margin: 0 0 10px; padding: 8px 10px; border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-sm); background: var(--wg-code-bg); font-size: 13px; }
  .route { display: grid; grid-template-columns: 110px minmax(0, 1fr); gap: 8px; }
  .lbl { color: var(--wg-code-note); font-size: 12px; padding-top: 1px; }
  .gh { color: var(--faint); font-size: 12px; }
  code { font: 12px var(--mono); overflow-wrap: anywhere; }
  .files { list-style: none; margin: 4px 0 0; padding: 0; display: grid; gap: 2px; }
  .files li { display: flex; gap: 8px; align-items: baseline; min-width: 0; }
  .st { flex: none; width: 16px; text-align: center; font: 600 11px var(--mono); color: var(--muted); }
  .st[data-st='A'] { color: var(--wg-ok); }
  .st[data-st='D'] { color: var(--danger); }
  .path { font: 12px var(--mono); overflow-wrap: anywhere; min-width: 0; }
  .more { color: var(--faint); font-size: 12px; padding-left: 24px; }
  .note, .muted { margin: 4px 0 0; color: var(--muted); font-size: 12.5px; }
  .bad { margin: 0; color: var(--danger); font-size: 13px; }
  @media (max-width: 520px) { .route { grid-template-columns: 1fr; gap: 0; } }
</style>
