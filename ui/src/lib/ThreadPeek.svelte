<script>
  // A sub-agent's thread beside the conversation that started it (audit
  // 6C): read only, live (its own events), its texts and actions; « Plein
  // écran » opens it as a page. On a narrow screen the link opens the page.
  import { onDestroy } from 'svelte'
  import { base } from './base.js'
  import { api, listen } from './api.js'
  import Markdown from './Markdown.svelte'
  import Tool from './Tool.svelte'
  import Icon from './Icon.svelte'

  let { id, onclose } = $props()
  let t = $state(null)
  let error = $state('')
  let stop = null

  async function load() {
    try { t = await api.thread(id); error = '' } catch (e) { error = e.message }
  }
  $effect(() => {
    const thread = id
    t = null
    void load()
    stop?.()
    // Live: a new message or the run's end reloads it (small threads).
    stop = listen(thread, (name) => { if (name === 'message' || name === 'run') void load() }, () => {})
    return () => stop?.()
  })
  onDestroy(() => stop?.())

  const results = $derived(new Map((t?.messages ?? []).flatMap((m) => m.parts).filter((p) => p.type === 'tool_result').map((p) => [p.id, p])))
  // What it was asked: the opening's instructions (subtasks.rs), the rest is the run.
  const asked = $derived.by(() => {
    const first = t?.messages?.find((m) => m.role === 'user')
    const text = first?.parts.filter((p) => p.type === 'text').map((p) => p.text).join('\n') ?? ''
    const at = text.indexOf('## Instructions')
    return at >= 0 ? text.slice(at + 15).trim() : text
  })
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') onclose?.() }} />
<aside class="peek" aria-label="Sous-agent">
  <header>
    <Icon name="layers" size={15} />
    <strong title={t?.thread?.title ?? ''}>{(t?.thread?.title ?? 'Sous-agent').replace(/^↳\s*/, '')}</strong>
    {#if t?.running}<span class="live">en cours</span>{:else if t?.thread?.status}<span class="st">{t.thread.status === 'done' ? 'fini' : t.thread.status}</span>{/if}
    <a href="{base}/t/{id}" onclick={() => onclose?.()}>Plein écran</a>
    <button class="icon" aria-label="Fermer" onclick={() => onclose?.()}><Icon name="close" size={15} /></button>
  </header>
  <div class="body">
    {#if error}<p class="fail">{error}</p>
    {:else if !t}<p class="hint">Chargement…</p>
    {:else}
      {#if asked}<details><summary>Ce qui lui a été demandé</summary><div class="asked">{asked}</div></details>{/if}
      {#each t.messages.filter((m) => m.role === 'assistant') as m (m.id)}
        {#each m.parts as p, i (i)}
          {#if p.type === 'text' && p.text.trim()}<Markdown text={p.text} />
          {:else if p.type === 'tool_call'}<Tool call={p} result={results.get(p.id)} />{/if}
        {/each}
      {/each}
      {#if t.running && t.partial}{#each t.partial.parts ?? [] as p, i (i)}{#if p.type === 'text'}<Markdown text={p.text} streaming />{/if}{/each}{/if}
    {/if}
  </div>
</aside>

<style>
  .peek { position: fixed; z-index: 40; top: 0; right: 0; bottom: 0; width: min(440px, 92vw); display: flex; flex-direction: column; background: var(--sand); border-left: 1px solid var(--line); box-shadow: var(--shadow); padding-top: env(safe-area-inset-top, 0px); padding-bottom: env(safe-area-inset-bottom, 0px); }
  header { display: flex; align-items: center; gap: 8px; padding: 10px 12px; border-bottom: 1px solid var(--line); color: var(--muted); }
  header strong { flex: 1; min-width: 0; color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 600 15px var(--title); }
  header a { font-size: 13px; }
  .live { font-size: 12px; color: var(--accent-text); }
  .st { font-size: 12px; }
  .body { flex: 1; overflow-y: auto; padding: 12px 14px; display: grid; gap: 8px; align-content: start; font-size: 14px; }
  details summary { cursor: pointer; font-size: 13px; color: var(--muted); }
  .asked { margin-top: 6px; white-space: pre-wrap; overflow-wrap: anywhere; font-size: 13px; }
  .hint { color: var(--faint); font-size: 13px; }
  .fail { color: var(--danger); }
</style>
