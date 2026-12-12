<script>
  // A skill the assistant suggested after a task (skill_suggest,
  // agent/src/suggest.rs, docs/BACKLOG.md 03). Nothing is written until the
  // owner clicks here: keep it for themselves, for the team (an admin's on
  // the team's memory at once, a member's as their proposal an admin
  // accepts), edit it first, or ignore it. Its state comes from the server
  // (the same after a reload). Not theirs (an admin reading another's
  // task): a tool line.
  import Icon from './Icon.svelte'
  import Tool from './Tool.svelte'
  import Markdown from './Markdown.svelte'
  import { api } from './api.js'
  import { base } from './base.js'

  let { call, result = null, id, live = false } = $props()

  let s = $state(null)
  let missing = $state(false)
  let editing = $state(false)
  let text = $state('')
  let busy = $state('')
  let error = $state('')
  let showBase = $state(false)

  $effect(() => {
    const want = id
    api.skillSuggestion(want).then((r) => { if (want === id) { s = r; text = r.content } }).catch(() => (missing = true))
  })

  const WHOSE = { me: 'le vôtre', team: "celui de l'équipe", common: 'un skill commun de wagudesk' }
  const body = (t) => t.replace(/^---\n[\s\S]*?\n---\n/, '').trim()

  async function act(action) {
    busy = action
    error = ''
    try {
      s = await api.decideSuggestion(id, action, editing ? text : undefined)
      editing = false
    } catch (e) {
      error = e.message
      if (e.status === 409 && /déjà tranchée/.test(e.message)) s = await api.skillSuggestion(id).catch(() => s)
    }
    busy = ''
  }
</script>

{#if missing}
  <Tool {call} {result} {live} />
{:else if s}
  <div class="note" data-status={s.status}>
    <div class="head"><Icon name="spark" size={16} /> <span>Skill proposé</span> <code>{s.path}</code></div>
    <strong class="title">{s.name}</strong>
    {#if s.update_of}<p class="upd">Mise à jour d'un skill existant ({WHOSE[s.update_of] ?? s.update_of}) : il serait remplacé par ce texte. {#if s.base}<button class="link" onclick={() => (showBase = !showBase)}>{showBase ? 'Masquer la version actuelle' : 'Voir la version actuelle'}</button>{/if}</p>
      {#if showBase && s.base}<pre class="base">{s.base}</pre>{/if}
    {/if}
    {#if editing}
      <textarea bind:value={text} rows="14" aria-label="Texte du skill" spellcheck="true"></textarea>
    {:else}
      <div class="text"><Markdown text={body(s.content)} /></div>
    {/if}
    {#if s.status === 'open' || s.status === 'deciding'}
      <div class="actions">
        <button class="btn" disabled={!!busy} onclick={() => act('me')}><Icon name="save" size={15} /> {busy === 'me' ? 'Enregistrement…' : 'Enregistrer pour moi'}</button>
        <button class="btn ghost" disabled={!!busy} onclick={() => act('team')}><Icon name="users" size={15} /> {busy === 'team' ? 'Envoi…' : s.admin ? "Enregistrer pour l'équipe" : "Proposer à l'équipe"}</button>
        <button class="btn ghost" disabled={!!busy} onclick={() => { editing = !editing; if (!editing) text = s.content }}>{editing ? "Annuler la modification" : 'Modifier'}</button>
        <button class="btn ghost" disabled={!!busy} onclick={() => act('ignore')}>{busy === 'ignore' ? '…' : 'Ignorer'}</button>
      </div>
      <p class="hint">Rien n'est enregistré sans vous. {s.admin ? "Pour l'équipe : toute l'équipe le verra." : "Pour l'équipe : une admin l'accepte d'abord (Mémoire › Propositions)."}</p>
    {:else}
      <div class="actions">
        {#if s.status === 'saved'}
          <span class="ok"><Icon name="check" size={15} /> Enregistré {s.scope === 'team' ? "dans la mémoire de l'équipe" : 'dans votre mémoire'} : l'assistant le suivra à partir du prochain message</span>
          <a class="see" href="{base}/memoire?scope={s.scope}&path={encodeURIComponent(s.path)}">Voir dans Mémoire</a>
        {:else if s.status === 'proposed'}
          <span class="ok"><Icon name="check" size={15} /> Proposé à l'équipe : il s'appliquera quand une admin l'aura accepté</span>
          <a class="see" href="{base}/memoire?scope=team">Voir dans Mémoire</a>
        {:else}
          <span class="gone">Ignoré : l'assistant ne le proposera plus pendant 30 jours</span>
        {/if}
      </div>
    {/if}
    {#if error}<p class="err"><Icon name="alert" size={14} /> {error}</p>{/if}
  </div>
{/if}

<style>
  .note { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px dashed color-mix(in srgb, var(--accent) 45%, transparent); background: var(--surface); font-size: 14px; }
  .note[data-status='ignored'] .text { color: var(--faint); }
  .head { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .head code { text-transform: none; letter-spacing: 0; font: 12px var(--mono); color: var(--muted); overflow-wrap: anywhere; }
  .title { display: block; margin: 6px 0 4px; font-size: 15px; }
  .upd { margin: 4px 0 6px; font-size: 13px; color: var(--muted); }
  .link { border: 0; background: none; padding: 0; color: var(--accent-text); font: inherit; cursor: pointer; }
  .base { margin: 0 0 8px; padding: 8px 10px; max-height: 240px; overflow: auto; border-radius: 8px; background: var(--wg-code-bg); border: 1px solid var(--wg-code-line); font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .text :global(.md) { margin: 0; font-size: 13.5px; }
  .text :global(h2) { font-size: 13px; margin: 10px 0 2px; }
  textarea { width: 100%; box-sizing: border-box; margin-top: 4px; padding: 8px 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--wg-bg, var(--surface)); color: var(--ink); font: 12.5px/1.5 var(--mono); resize: vertical; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; margin-top: 12px; }
  .hint { margin: 8px 0 0; font-size: 12.5px; color: var(--faint); }
  .see { font-size: 13px; color: var(--accent-text); }
  .ok { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--ok); }
  .gone { font-size: 13px; color: var(--faint); }
  .err { display: flex; align-items: center; gap: 6px; margin: 8px 0 0; font-size: 13px; color: var(--danger); }
</style>
