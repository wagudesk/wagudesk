<script>
  // A pull request on GitHub (github_pr_open, github_pr_status:
  // agent/src/github.rs, docs/BACKLOG.md 13): its link, draft or not, the
  // branch and its base, and the checks' state as GitHub says it now (GET
  // /api/v1/github/pr; « Actualiser » asks again). A check that failed is
  // never shown like one that has not run yet: « en attente », « en
  // cours », « réussi », « échoué », « aucun test ».
  import Icon from './Icon.svelte'
  import Tool from './Tool.svelte'
  import { api } from './api.js'

  let { call, result = null, pr, live = false } = $props()

  let v = $state(null)
  let error = $state('')
  let busy = $state(false)

  async function load() {
    busy = true
    error = ''
    try { v = await api.githubPr(pr.repo, pr.branch) } catch (e) { error = e.message } finally { busy = false }
  }
  $effect(() => { pr.repo; pr.branch; load() })

  const STATE = { open: 'ouverte', closed: 'fermée', merged: 'fusionnée' }
  const p = $derived(v?.pr)
  // The model's answer until the page has read GitHub (the link stays).
  const fallback = $derived(/https:\/\/\S+\/pull\/\d+/.exec(result?.text || '')?.[0] ?? null)
</script>

{#if result && !result.ok}
  <Tool {call} {result} {live} />
{:else}
  <div class="pr" data-testid="pr-card" data-checks={p?.checks?.state ?? ''}>
    <div class="head">
      <Icon name="layers" size={16} /> <span>Pull request</span>
      {#if p}<span class="badge" class:draft={p.draft && p.state === 'open'}>{p.draft && p.state === 'open' ? 'brouillon' : STATE[p.state] ?? p.state}</span>{/if}
    </div>
    <a class="title" href={p?.url ?? fallback} target="_blank" rel="noopener noreferrer">
      #{p?.number ?? pr.number} {p?.title ?? ''} <Icon name="external" size={13} />
    </a>
    <div class="route"><code>{pr.branch}</code> → <code>{v?.base ?? '…'}</code> <span class="repo">{pr.repo}{v ? ` (${v.github})` : ''}</span></div>
    {#if error}
      <p class="err">{error}</p>
    {:else if p}
      <div class="checks" data-state={p.checks.state}>
        <span class="dot"></span><strong>Tests : {p.checks.label}</strong>
        {#if p.checks.items.length}<span class="count">{p.checks.items.length} vérification{p.checks.items.length > 1 ? 's' : ''}</span>{/if}
      </div>
      {#if p.checks.items.length}
        <ul>
          {#each p.checks.items as c, i (i)}
            <li data-state={c.state}><span class="dot"></span>{#if c.url}<a href={c.url} target="_blank" rel="noopener noreferrer">{c.name}</a>{:else}<span>{c.name}</span>{/if}<span class="lab">{c.label}</span></li>
          {/each}
        </ul>
      {:else}
        <p class="hint">Aucun test n'a encore été signalé sur ce commit.</p>
      {/if}
      {#if !p.synced}<p class="hint">GitHub n'a pas encore reçu le dernier commit de la branche : les tests ci-dessus portent sur la version précédente.</p>{/if}
    {/if}
    <div class="actions">
      <button class="btn ghost small" disabled={busy} onclick={load}><Icon name="reset" size={14} /> {busy ? 'Lecture…' : 'Actualiser'}</button>
    </div>
    <p class="hint">Rien n'est fusionné par l'assistant : la relecture et la fusion se font sur GitHub.</p>
  </div>
{/if}

<style>
  .pr { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); font-size: 14px; }
  .head { display: flex; align-items: center; gap: 7px; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .badge { margin-left: auto; text-transform: none; letter-spacing: 0; font-weight: 550; font-size: 12px; color: var(--muted); background: var(--sand); border-radius: 6px; padding: 1px 8px; }
  .badge.draft { color: var(--accent-text); background: var(--accent-soft); }
  .title { display: inline-flex; align-items: center; gap: 6px; margin: 6px 0 2px; font-size: 15px; font-weight: 600; color: var(--ink); overflow-wrap: anywhere; }
  .route { color: var(--muted); font-size: 13px; overflow-wrap: anywhere; }
  .repo { color: var(--faint); font-size: 12.5px; }
  code { font: 12px var(--mono); }
  .checks { display: flex; align-items: center; gap: 8px; margin-top: 10px; }
  .count { color: var(--faint); font-size: 12.5px; }
  .dot { flex: none; width: 9px; height: 9px; border-radius: 50%; background: var(--faint); }
  [data-state='success'] > .dot { background: var(--wg-ok); }
  [data-state='failure'] > .dot { background: var(--danger); }
  [data-state='running'] > .dot { background: var(--accent); animation: pulse 1.2s ease-in-out infinite; }
  [data-state='pending'] > .dot { background: transparent; border: 2px solid var(--faint); width: 7px; height: 7px; }
  [data-state='none'] > .dot { background: var(--line); }
  .checks[data-state='failure'] strong { color: var(--danger); }
  @keyframes pulse { 50% { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { [data-state='running'] > .dot { animation: none; } }
  ul { list-style: none; margin: 6px 0 0; padding: 0; display: grid; gap: 3px; }
  li { display: flex; align-items: center; gap: 8px; font-size: 13px; min-width: 0; }
  li a, li span:not(.dot):not(.lab) { overflow-wrap: anywhere; min-width: 0; }
  .lab { margin-left: auto; color: var(--muted); font-size: 12.5px; flex: none; }
  li[data-state='failure'] .lab { color: var(--danger); font-weight: 600; }
  .actions { display: flex; gap: 8px; margin-top: 10px; }
  .hint { margin: 6px 0 0; font-size: 12.5px; color: var(--faint); }
  .err { margin: 8px 0 0; color: var(--danger); font-size: 13px; }
</style>
