<script>
  // What a merge would do, in its gate (github_pr_merge waits for the
  // user's yes: agent/src/merge.rs, docs/developers/self-development.md
  // Lot 3): the repository, the title, head → base, the files, the
  // commits, the checks and the exact head commit, from the server (GET
  // /api/v1/github/merge), never from the model's words. The commit the
  // call names (`sha`) is compared with GitHub's head now: if they differ,
  // or a check is not green, it is said here before anyone answers.
  import { api } from './api.js'

  let { repo, number, sha } = $props()
  let v = $state(null)
  let error = $state('')

  $effect(() => {
    const [r, n] = [repo, number]
    v = null
    error = ''
    if (typeof r !== 'string' || !Number.isInteger(Number(n))) { error = 'Dépôt ou numéro manquant.'; return }
    api.githubMerge(r, n).then((x) => { if (r === repo && n === number) v = x }).catch((e) => (error = e.message))
  })

  const SHOWN = 8
  const ST = { A: 'ajouté', M: 'modifié', D: 'supprimé', R: 'renommé' }
  const moved = $derived(!!v && (typeof sha !== 'string' || sha.trim().toLowerCase() !== v.head_sha.toLowerCase()))
</script>

<div class="prp" data-testid="merge-preview">
  {#if error}
    <p class="bad">Elle sera refusée : {error}</p>
  {:else if !v}
    <p class="muted">Lecture de la pull request sur GitHub…</p>
  {:else}
    <div class="route"><span class="lbl">Dépôt</span><span>{v.repo} <span class="gh">({v.github})</span></span></div>
    <div class="route"><span class="lbl">Pull request</span><span><a href={v.url} target="_blank" rel="noopener noreferrer">#{v.number} {v.title}</a>{#if v.draft} <span class="gh">(brouillon : passée en « prête » d'abord)</span>{/if}</span></div>
    <div class="route"><span class="lbl">Fusion</span><span><code>{v.head}</code> → <code>{v.base}</code> <span class="gh">(squash{v.delete_branch ? ', puis la branche supprimée' : ''})</span></span></div>
    <div class="route"><span class="lbl">Commit</span><span><code class="sha" data-testid="merge-sha">{v.head_sha}</code></span></div>
    <div class="route"><span class="lbl">Tests</span><span class="checks" data-state={v.checks.state}>{v.checks.label}{#if v.checks.items.length} ({v.checks.items.map((c) => `${c.name} : ${c.label}`).join(', ')}){/if}</span></div>
    <div class="route"><span class="lbl">Changements</span><span>{v.files_total} fichier{v.files_total > 1 ? 's' : ''}{v.commits.length ? `, ${v.commits.length} commit${v.commits.length > 1 ? 's' : ''}` : ''}</span></div>
    {#if v.files.length}
      <ul class="files">
        {#each v.files.slice(0, SHOWN) as f (f.path)}<li><span class="st" data-st={f.status[0]} title={ST[f.status[0]] ?? f.status}>{f.status[0]}</span><span class="path">{f.path}</span></li>{/each}
        {#if v.files_total > SHOWN}<li class="more">et {v.files_total - SHOWN} autre{v.files_total - SHOWN > 1 ? 's' : ''}</li>{/if}
      </ul>
    {/if}
    {#if v.commits.length}
      <ul class="files">
        {#each v.commits.slice(-SHOWN) as c (c.commit)}<li><code class="st">{c.commit}</code><span class="path">{c.subject}</span></li>{/each}
      </ul>
    {/if}
    {#if moved}
      <p class="bad">Le commit demandé ({typeof sha === 'string' ? sha.slice(0, 12) : '?'}) n'est plus celui de la pull request : elle sera refusée.</p>
    {:else if v.refusal}
      <p class="bad">Elle sera refusée : {v.refusal}</p>
    {:else}
      <p class="note">Fusion dans {v.base} de ce commit exactement ; refusée si la pull request change d'ici là.</p>
    {/if}
  {/if}
</div>

<style>
  .prp { display: grid; gap: 4px; margin: 0 0 10px; padding: 8px 10px; border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-sm); background: var(--wg-code-bg); font-size: 13px; }
  .route { display: grid; grid-template-columns: 110px minmax(0, 1fr); gap: 8px; min-width: 0; }
  .route > span { min-width: 0; overflow-wrap: anywhere; }
  .lbl { color: var(--wg-code-note); font-size: 12px; padding-top: 1px; }
  .gh { color: var(--faint); font-size: 12px; }
  code { font: 12px var(--mono); overflow-wrap: anywhere; }
  .checks[data-state='success'] { color: var(--wg-ok); }
  .checks[data-state='failure'] { color: var(--danger); }
  .files { list-style: none; margin: 4px 0 0; padding: 0; display: grid; gap: 2px; }
  .files li { display: flex; gap: 8px; align-items: baseline; min-width: 0; }
  .st { flex: none; min-width: 16px; text-align: center; font: 600 11px var(--mono); color: var(--muted); }
  .st[data-st='A'] { color: var(--wg-ok); }
  .st[data-st='D'] { color: var(--danger); }
  .path { font: 12px var(--mono); overflow-wrap: anywhere; min-width: 0; }
  .more { color: var(--faint); font-size: 12px; padding-left: 24px; }
  .note, .muted { margin: 4px 0 0; color: var(--muted); font-size: 12.5px; }
  .bad { margin: 0; color: var(--danger); font-size: 13px; }
  @media (max-width: 520px) { .route { grid-template-columns: 1fr; gap: 0; } }
</style>
