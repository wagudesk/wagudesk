<script>
  // One tool call: its name, its state, and on demand its arguments and
  // result. A call waiting for the user's yes (gate) is shown open, with
  // the two buttons.
  import Icon from './Icon.svelte'
  import { toolLabel, argLines, opensPr, opensRelease, mergesPr, isRoutine } from './tools.js'
  import PrPreview from './PrPreview.svelte'
  import ReleasePreview from './ReleasePreview.svelte'
  import MergePreview from './MergePreview.svelte'
  import { base } from './base.js'

  let { call, result = null, gate = null, live = false, expanded = false, onanswer, onServer = false } = $props()

  // A scheduled or background task's code workspace is the server machine (vm-runner), not the page's.
  const t = $derived.by(() => { const l = toolLabel(call.name, call.args); return onServer && /^code__/.test(call.name ?? '') ? { ...l, server: 'Machine serveur' } : l })
  const state = $derived(
    result ? (result.ok ? 'ok' : gate?.answer === 'deny' ? 'denied' : 'error')
    : gate && gate.answer === null ? 'gate'
    : gate?.answer === 'deny' ? 'denied'
    : live ? 'running' : 'stopped',
  )
  const STATE = { ok: 'Fait', error: 'Erreur', denied: 'Refusé', gate: 'À confirmer', running: 'En cours', stopped: 'Interrompu' }
  let open = $state(false)
  // The display mode ("ouvert": details open) sets it; a click still toggles.
  // A routine's report opens by itself: it is the result, not a detail.
  $effect(() => { open = expanded || (isRoutine(call.name) && !!result) })
  // A publication's card (agent/src/publish_gate.rs): its last line
  // « Aperçu : <url> » becomes a link.
  const gatePrompt = $derived.by(() => {
    const m = /\nAperçu : (https?:\/\/\S+)$/.exec(gate?.prompt || '')
    return m ? { text: gate.prompt.slice(0, m.index), preview: m[1] } : { text: gate?.prompt || '', preview: null }
  })
  let busy = $state(false)
  const args = $derived(argLines(call.args))
  // A file handed to the user (vm_get): its download, even if the answer forgets the link.
  const file = $derived(result?.ok ? /\[([^\]]*)\]\((\/api\/v1\/threads\/[0-9a-f-]{36}\/files\/[0-9a-f-]{36})\)/.exec(result.text || '') : null)

  async function answer(allow) {
    busy = true
    try { await onanswer?.(call.id, allow) } finally { busy = false }
  }
</script>

<div class="tool" id="call-{call.id}" data-state={state}>
  {#if state === 'gate'}
    <div class="gate">
      <div class="gate-head"><Icon name="shield" size={16} /> <strong>{t.label}</strong>{#if t.server}<span class="srv">{t.server}</span>{/if}</div>
      <!-- A gate's own words when it has some (a procedure's: agent/src/procedure.rs). -->
      <p>{gatePrompt.text || 'L\'assistant demande votre accord avant de continuer.'}</p>
      {#if gatePrompt.preview}<p class="gate-link"><a href={gatePrompt.preview} target="_blank" rel="noopener noreferrer" data-testid="gate-preview"><Icon name="external" size={14} /> Voir l'aperçu</a></p>{/if}
      {#if args.length}
        <dl>{#each args as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}</dl>
      {/if}
      {#if opensPr(call.name)}<PrPreview repo={call.args?.repo} branch={call.args?.branch} />{/if}
      {#if opensRelease(call.name)}<ReleasePreview commit={call.args?.commit} />{/if}
      {#if mergesPr(call.name)}<MergePreview repo={call.args?.repo} number={call.args?.number} sha={call.args?.sha} />{/if}
      {#if onanswer}<div class="gate-actions">
        <button class="btn" disabled={busy} onclick={() => answer(true)}><Icon name="check" size={16} /> Autoriser</button>
        <button class="btn ghost" disabled={busy} onclick={() => answer(false)}>Refuser</button>
      </div>{:else}<p class="srv">Attend la réponse de la personne au nom de qui la tâche tourne.</p>{/if}
    </div>
  {:else}
    <button class="row" onclick={() => (open = !open)} aria-expanded={open}>
      <span class="dot">
        {#if state === 'running'}<span class="spin"></span>
        {:else if state === 'ok'}<Icon name="check" size={14} />
        {:else if state === 'error' || state === 'denied'}<Icon name="x" size={14} />
        {:else}<Icon name="tool" size={14} />{/if}
      </span>
      <span class="label">{t.label}</span>
      {#if t.server}<span class="srv">{t.server}</span>{/if}
      <span class="st">{STATE[state]}</span>
      <span class="chev" class:open><Icon name="chevron" size={14} /></span>
    </button>
    {#if file}<a class="dl" href="{base}{file[2]}" download><Icon name="down" size={14} /> Télécharger {file[1]}</a>{/if}
    {#if open}
      <div class="detail">
        <div class="raw">{t.raw}</div>
        {#if args.length}<dl>{#each args as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}</dl>{/if}
        {#if result?.text}<pre>{result.text}</pre>{/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .tool { border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-md); background: var(--wg-code-bg); color: var(--wg-code-text); margin: 6px 0; font-size: 12.5px; overflow: hidden; }
  .row { display: flex; align-items: center; gap: 8px; width: 100%; padding: 9px 14px; border: 0; background: var(--wg-code-head); cursor: pointer; text-align: left; }
  .row:hover { background: var(--wg-surface); }
  .dot { display: inline-flex; align-items: center; justify-content: center; width: 20px; height: 20px; border-radius: 6px; border: 1px solid var(--wg-code-line); color: var(--muted); flex: none; }
  [data-state='ok'] .dot { color: var(--wg-ok); }
  [data-state='error'] .dot, [data-state='denied'] .dot { color: var(--wg-error); }
  .label { font-weight: 550; color: var(--wg-text); }
  .srv { font-size: 11px; color: var(--wg-code-note); border: 1px solid var(--wg-code-line); border-radius: 6px; padding: 0 6px; }
  .st { margin-left: auto; font-size: 11.5px; color: var(--wg-muted); }
  [data-state='error'] .st, [data-state='denied'] .st { color: var(--danger); }
  .chev { display: inline-flex; color: var(--faint); transition: transform .15s; }
  .chev.open { transform: rotate(90deg); }
  .detail { padding: 12px 14px; border-top: 1px solid var(--wg-code-line); }
  .raw { font: 11.5px/1.6 var(--mono); color: var(--wg-code-note); margin-bottom: 6px; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 3px 14px; margin: 0 0 8px; font-size: 12.5px; }
  dt { color: var(--wg-code-note); font-family: var(--mono); font-size: 11.5px; padding-top: 1px; }
  dd { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  pre { margin: 0; max-height: 280px; overflow: auto; background: var(--wg-bg); border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-sm); padding: 8px 10px; color: var(--wg-code-text); font: 11.5px/1.6 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .spin { width: 12px; height: 12px; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .gate { padding: 12px 14px; border-radius: var(--wg-radius-md); background: var(--accent-soft); border: 1px solid color-mix(in srgb, var(--wg-accent-3) 45%, transparent); color: var(--wg-text); }
  .tool[data-state='gate'] { border: 0; }
  .gate-head { display: flex; align-items: center; gap: 8px; color: var(--accent-text); }
  .gate-head strong { color: var(--ink); }
  .gate p { margin: 6px 0 8px; color: var(--muted); }
  .gate-link a { display: inline-flex; align-items: center; gap: 6px; color: var(--accent-text); font-weight: 500; }
  .gate dl { background: var(--wg-code-bg); border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-sm); padding: 8px 10px; }
  .gate-actions { display: flex; gap: 8px; }
  .dl { display: inline-flex; align-items: center; gap: 6px; margin: 0 10px 8px 38px; padding: 4px 10px; border-radius: 8px; background: var(--accent-soft); color: var(--accent-text); font-size: 13px; font-weight: 550; text-decoration: none; }
  .dl:hover { text-decoration: underline; }
</style>
