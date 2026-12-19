<script>
  // The first message of a thread the machine started (a scheduled task's
  // run: agent/src/schedule.rs start; a sub-agent: agent/src/subtasks.rs
  // opening): what the model was told, shown as what it is (a card saying
  // where the thread comes from, the instructions folded) rather than as a
  // message of the user's.
  import Icon from './Icon.svelte'
  import { base } from './base.js'

  let { kind, text = '', origin = null } = $props()

  const parsed = $derived.by(() => {
    if (kind === 'scheduled') {
      // « Tâche planifiée « T » (whose : path, how). Personne ne suit … \n\n<body> »
      const m = /^Tâche planifiée « (.+?) » \((.+?)\)\./.exec(text)
      const body = text.includes('\n\n') ? text.slice(text.indexOf('\n\n') + 2) : ''
      const how = m?.[2] ?? ''
      return { icon: 'clock', what: 'Tâche planifiée', title: m?.[1] ?? '', meta: /lancée à la main/.test(how) ? 'lancée à la main' : (/planifiée `(.+?)`/.exec(how)?.[1] ? `passage prévu (${/planifiée `(.+?)`/.exec(how)[1]})` : ''), where: how.split(',')[0] ?? '', body }
    }
    if (kind === 'sub') {
      const at = text.indexOf('## Instructions')
      const body = at >= 0 ? text.slice(at + '## Instructions'.length).trim() : text
      return { icon: 'layers', what: 'Sous-agent', title: '', meta: 'lancé par l\'assistant', where: '', body }
    }
    // A procedure (agent/src/procedure.rs): what it is for, no instructions (no model in it).
    if (kind === 'procedure') return { icon: 'layers', what: 'Procédure', title: '', meta: '', where: text.replace(/^Procédure « [^»]+ » : /, ''), body: '' }
    return { icon: 'tasks', what: 'Tâche de fond', title: '', meta: '', where: '', body: text }
  })
</script>

<div class="opening">
  <div class="head">
    <span class="ic"><Icon name={parsed.icon} size={15} /></span>
    <span class="what">{parsed.what}</span>
    {#if parsed.title}<strong class="title">{parsed.title}</strong>{/if}
    {#if parsed.meta}<span class="meta">· {parsed.meta}</span>{/if}
  </div>
  <div class="links">
    {#if kind === 'scheduled'}
      {#if parsed.where}<span>{parsed.where}</span>{/if}
      {#if origin?.path}<a href="{base}/activite/tache?{new URLSearchParams({ scope: origin.scope, path: origin.path, ...(origin.of ? { of: origin.of } : {}) })}">Page de la tâche</a>{:else}<a href="{base}/activite?vue=planifiees">Voir dans « Planifiées »</a>{/if}
    {:else if kind === 'sub' && origin?.parent}
      <span>Depuis <a href="{base}/t/{origin.parent}">{origin.parent_title || 'la conversation'}</a></span>
    {:else if kind === 'procedure' && parsed.where}
      <span>{parsed.where}</span>
    {/if}
  </div>
  {#if parsed.body}
    <details>
      <summary>Instructions données à l'assistant</summary>
      <div class="body">{parsed.body}</div>
    </details>
  {/if}
</div>

<style>
  .opening { align-self: stretch; border: 1px dashed var(--wg-line); border-radius: var(--wg-radius-md); padding: 10px 14px; display: grid; gap: 6px; font-size: 14px; color: var(--wg-muted); }
  .head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .ic { display: inline-flex; color: var(--wg-accent-3, var(--accent)); }
  .what { font-size: 12px; font-weight: 600; text-transform: uppercase; letter-spacing: .04em; }
  .title { color: var(--wg-text); font-weight: 600; }
  .meta { font-size: 13px; }
  .links { display: flex; flex-wrap: wrap; gap: 4px 14px; font-size: 13px; }
  .links:empty { display: none; }
  details summary { cursor: pointer; font-size: 13px; }
  .body { margin-top: 6px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--wg-text); font-size: 14px; }
</style>
