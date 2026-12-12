<script>
  // Search in my conversations (agent/src/search.rs, docs/BACKLOG.md 08):
  // words or a "phrase", accents ignored. While a query is typed, its
  // results take the list's place; one opens its thread at the message.
  import { base } from './base.js'
  import { api } from './api.js'
  import { app } from './state.svelte.js'
  import Icon from './Icon.svelte'

  /** Whether results are shown (the sidebar hides its list meanwhile). */
  let { active = $bindable(false) } = $props()

  let q = $state('')
  let results = $state([])
  let loading = $state(false)
  let failure = $state('')
  let input = $state()
  let seq = 0

  const words = (s) => (s.match(/[\p{L}\p{N}]/gu) ?? []).length
  $effect(() => { active = words(q) >= 2 })

  // Typed: asked 250 ms after the last key; an older answer is dropped.
  $effect(() => {
    const query = q.trim()
    if (words(query) < 2) { results = []; failure = ''; loading = false; return }
    loading = true
    const n = ++seq
    const t = setTimeout(async () => {
      try {
        const r = await api.search(query, 30)
        if (n === seq) { results = r; failure = '' }
      } catch (e) {
        if (n === seq) { results = []; failure = e.message }
      } finally {
        if (n === seq) loading = false
      }
    }, 250)
    return () => clearTimeout(t)
  })

  function clear() { q = ''; input?.focus() }
  function onkeydown(e) { if (e.key === 'Escape' && q) { e.preventDefault(); clear() } }

  const href = (r) => `${base}/t/${r.thread}${r.message ? `?m=${encodeURIComponent(r.message)}` : ''}`
  const when = (at) => {
    const d = new Date(at), now = new Date()
    const opts = d.getFullYear() === now.getFullYear() ? { day: 'numeric', month: 'short' } : { day: 'numeric', month: 'short', year: 'numeric' }
    return d.toLocaleDateString('fr-CH', opts)
  }
  const who = (r) => (r.role === 'user' ? (r.shared_by ? 'Message' : 'Vous') : app.me?.assistant || 'Assistant')
  // A conversation shared with me (docs/BACKLOG.md 09): its owner's name.
  const sharedBy = (r) => r.shared_by && (app.threads.find((t) => t.id === r.thread)?.shared_by_name ?? r.shared_by)
</script>

<div class="side-search">
  <label class="box">
    <Icon name="search" size={15} />
    <input bind:this={input} bind:value={q} {onkeydown} type="search" placeholder="Rechercher dans les messages" aria-label="Rechercher dans les conversations" autocomplete="off" spellcheck="false" />
    {#if q}<button class="icon x" type="button" aria-label="Effacer la recherche" title="Effacer" onclick={clear}><Icon name="close" size={13} /></button>{/if}
  </label>
  {#if active}
    <div class="results" role="region" aria-label="Résultats de la recherche" aria-busy={loading}>
      {#if failure}
        <p class="none err">{failure}</p>
      {:else if loading && !results.length}
        <p class="none">Recherche…</p>
      {:else}
        {#each results as r (r.thread + ':' + (r.message ?? r.at))}
          <a class="hit" href={href(r)} onclick={() => (app.side = false)}>
            <span class="head"><span class="title">{r.title || 'Sans titre'}</span><span class="date">{when(r.at)}</span></span>
            {#if r.shared_by}<span class="by">Partagé par {sharedBy(r)}</span>{/if}
            <span class="snip"><span class="who">{who(r)} :</span> {#each r.snippet as s}{#if s.hit}<mark>{s.text}</mark>{:else}{s.text}{/if}{/each}</span>
          </a>
        {:else}
          <p class="none">Aucun message ne correspond.<br /><small>Des mots ou une « expression exacte » entre guillemets ; les accents ne comptent pas.</small></p>
        {/each}
      {/if}
    </div>
  {/if}
</div>

<style>
  .side-search { display: flex; flex-direction: column; min-height: 0; gap: 6px; }
  .side-search:has(.results) { flex: 1; }
  .box { display: flex; align-items: center; gap: 7px; height: 34px; padding: 0 6px 0 10px; border: 1px solid var(--wg-line); border-radius: 9px; background: var(--wg-surface); color: var(--wg-muted); }
  .box:focus-within { border-color: var(--accent); }
  .box input { flex: 1; min-width: 0; border: 0; background: transparent; color: var(--wg-text); font: inherit; font-size: 13px; outline: none; }
  .box input::-webkit-search-cancel-button { display: none; }
  .x { width: 22px; height: 22px; }
  .results { flex: 1; overflow-y: auto; margin: 0 -4px; padding: 0 4px; display: flex; flex-direction: column; gap: 2px; }
  .hit { display: grid; gap: 3px; padding: 8px; border-radius: 9px; color: var(--wg-text); text-decoration: none; font-size: 13px; }
  .hit:hover, .hit:focus-visible { background: var(--wg-surface); }
  .head { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .title { flex: 1; min-width: 0; font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .date { flex: none; font-size: 11.5px; color: var(--wg-muted); }
  .by { font-size: 11.5px; color: var(--wg-muted); }
  .snip { color: var(--wg-muted); font-size: 12.5px; line-height: 1.45; overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .who { color: var(--wg-text); }
  mark { background: var(--accent-soft); color: var(--accent-text); border-radius: 3px; padding: 0 1px; }
  .none { font-size: 13px; color: var(--faint); padding: 8px; margin: 0; }
  .none small { font-size: 12px; }
  .err { color: var(--danger); }
</style>
