<script>
  // The assistant's improvement note (improvement_note, agent/src/builtin.rs):
  // a card the user may publish as a GitHub issue. The link opens GitHub's
  // new-issue form prefilled: nothing leaves without them, no token here.
  // Refused (notes off for the team): an ordinary tool line.
  import Icon from './Icon.svelte'
  import Tool from './Tool.svelte'
  import { app } from './state.svelte.js'

  let { call, result = null, live = false } = $props()

  const a = $derived(call.args ?? {})
  const body = $derived(
    `## Problème\n\n${a.problem ?? ''}\n\n## Proposition\n\n${a.proposal ?? ''}\n\n---\n_Noté par l'assistant ${app.me?.assistant ?? ''} (wagudesk)._`,
  )
  // GitHub refuses very long addresses: the body is cut to fit.
  const url = $derived.by(() => {
    const repo = app.me?.issues_repo
    if (!repo || !a.title) return null
    const text = body.length > 6000 ? body.slice(0, 6000) + '…' : body
    return `https://github.com/${repo}/issues/new?${new URLSearchParams({ title: a.title, body: text })}`
  })
  let copied = $state(false)

  async function copy() {
    try {
      await navigator.clipboard.writeText(`${a.title}\n\n${body}`)
      copied = true
      setTimeout(() => (copied = false), 2000)
    } catch {}
  }
</script>

{#if result && !result.ok}
  <Tool {call} {result} {live} />
{:else}
  <div class="note">
    <div class="head"><Icon name="spark" size={16} /> <span>Idée d'amélioration</span></div>
    <strong class="title">{a.title ?? ''}</strong>
    {#if a.problem}<div class="lbl">Problème</div><p>{a.problem}</p>{/if}
    {#if a.proposal}<div class="lbl">Proposition</div><p>{a.proposal}</p>{/if}
    <div class="actions">
      {#if url}<a class="btn" href={url} target="_blank" rel="noopener noreferrer"><Icon name="out" size={15} /> Publier sur GitHub</a>{/if}
      <button class="btn ghost" onclick={copy}>{copied ? 'Copié' : 'Copier'}</button>
    </div>
    <p class="hint">
      {#if url}GitHub ouvre l'issue déjà remplie : relisez-la avant de la créer (compte GitHub nécessaire). Rien n'est envoyé sans vous.{:else}À transmettre à l'équipe wagudesk.{/if}
    </p>
  </div>
{/if}

<style>
  .note { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px dashed color-mix(in srgb, var(--accent) 45%, transparent); background: var(--surface); font-size: 14px; }
  .head { display: flex; align-items: center; gap: 7px; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .title { display: block; margin: 6px 0 4px; font-size: 15px; }
  .lbl { margin-top: 8px; font-size: 12px; color: var(--faint); font-weight: 600; }
  p { margin: 2px 0 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
  .actions a { text-decoration: none; }
  .hint { margin-top: 8px; font-size: 12.5px; color: var(--faint); }
</style>
