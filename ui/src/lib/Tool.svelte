<script>
  // One tool call: its name, its state, and on demand its arguments and
  // result. A call waiting for the user's yes (gate) is shown open, with
  // the two buttons.
  import Icon from './Icon.svelte'
  import { toolLabel, argLines } from './tools.js'
  import { base } from './base.js'

  let { call, result = null, gate = null, live = false, expanded = false, onanswer } = $props()

  const t = $derived(toolLabel(call.name))
  const state = $derived(
    result ? (result.ok ? 'ok' : gate?.answer === 'deny' ? 'denied' : 'error')
    : gate && gate.answer === null ? 'gate'
    : gate?.answer === 'deny' ? 'denied'
    : live ? 'running' : 'stopped',
  )
  const STATE = { ok: 'Fait', error: 'Erreur', denied: 'Refusé', gate: 'À confirmer', running: 'En cours', stopped: 'Interrompu' }
  let open = $state(false)
  // The display mode ("ouvert": details open) sets it; a click still toggles.
  $effect(() => { open = expanded })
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
      <p>L'assistant demande votre accord avant de continuer.</p>
      {#if args.length}
        <dl>{#each args as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}</dl>
      {/if}
      <div class="gate-actions">
        <button class="btn" disabled={busy} onclick={() => answer(true)}><Icon name="check" size={16} /> Autoriser</button>
        <button class="btn ghost" disabled={busy} onclick={() => answer(false)}>Refuser</button>
      </div>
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
  .tool { border: 1px solid var(--line); border-radius: 10px; background: var(--surface); margin: 6px 0; font-size: 13.5px; }
  .row { display: flex; align-items: center; gap: 8px; width: 100%; padding: 7px 10px; border: 0; background: none; cursor: pointer; text-align: left; }
  .row:hover { background: var(--sand); border-radius: 10px; }
  .dot { display: inline-flex; align-items: center; justify-content: center; width: 20px; height: 20px; border-radius: 6px; background: var(--sand-2); color: var(--muted); flex: none; }
  [data-state='ok'] .dot { background: var(--ok-soft); color: var(--ok); }
  [data-state='error'] .dot, [data-state='denied'] .dot { background: var(--danger-soft); color: var(--danger); }
  .label { font-weight: 550; }
  .srv { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 6px; }
  .st { margin-left: auto; font-size: 12px; color: var(--faint); }
  [data-state='error'] .st, [data-state='denied'] .st { color: var(--danger); }
  .chev { display: inline-flex; color: var(--faint); transition: transform .15s; }
  .chev.open { transform: rotate(90deg); }
  .detail { padding: 2px 12px 10px 38px; }
  .raw { font: 12px var(--mono); color: var(--faint); margin-bottom: 6px; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 3px 10px; margin: 0 0 8px; font-size: 13px; }
  dt { color: var(--faint); font-family: var(--mono); font-size: 12px; padding-top: 1px; }
  dd { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  pre { margin: 0; max-height: 280px; overflow: auto; background: var(--sand); border-radius: 8px; padding: 8px 10px; font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .spin { width: 12px; height: 12px; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .gate { padding: 12px 14px; border-radius: 10px; background: var(--accent-soft); border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent); }
  .tool[data-state='gate'] { border: 0; }
  .gate-head { display: flex; align-items: center; gap: 8px; color: var(--accent); }
  .gate-head strong { color: var(--ink); }
  .gate p { margin: 6px 0 8px; color: var(--muted); }
  .gate dl { background: var(--surface); border-radius: 8px; padding: 8px 10px; }
  .gate-actions { display: flex; gap: 8px; }
  .dl { display: inline-flex; align-items: center; gap: 6px; margin: 0 10px 8px 38px; padding: 4px 10px; border-radius: 8px; background: var(--accent-soft); color: var(--accent); font-size: 13px; font-weight: 550; text-decoration: none; }
  .dl:hover { text-decoration: underline; }
</style>
