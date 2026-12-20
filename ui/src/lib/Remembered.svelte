<script>
  // What the assistant just kept in the member's own memory (docs/MEMORY.md
  // M3): no confirmation asked, but shown, with « Oublier » = undo that
  // commit through the API (agent/src/memory_api.rs), not through the
  // model. The passage is text, never HTML. Anything else: a tool line.
  import Icon from './Icon.svelte'
  import Tool from './Tool.svelte'
  import { api } from './api.js'
  import { base } from './base.js'
  import { remembered } from './tools.js'

  // of: whose memory it went to, by name, when not mine (a shared
  // thread, another member's run): hers to undo or open, not mine.
  let { call, result = null, live = false, of = null } = $props()

  const r = $derived(remembered(call, result))
  // idle, busy, done, error: in this page only (after a reload the server
  // answers « déjà annulé », taken as done).
  let phase = $state('idle')
  let error = $state('')

  async function forget() {
    phase = 'busy'
    error = ''
    try {
      await api.memoryRevert('me', r.commit)
      phase = 'done'
    } catch (e) {
      if (e.status === 409 && /déjà annulé/.test(e.message)) phase = 'done'
      else {
        phase = 'error'
        error = e.message
      }
    }
  }
</script>

{#if !r}
  <Tool {call} {result} {live} />
{:else}
  <div class="note" class:gone={phase === 'done'}>
    <div class="head"><Icon name="brain" size={16} /> <span>Retenu</span> {#if r.title}<span class="card">{r.title}{#if r.kind}{' '}<em>({r.kind})</em>{/if}</span>{:else}<code>{r.path}</code>{/if}</div>
    {#if r.whole}<div class="lbl">Fichier réécrit</div>{/if}
    <p class="pass">{r.passage}</p>
    {#if r.old}<div class="lbl">à la place de :</div><p class="pass old">{r.old}</p>{/if}
    <div class="actions">
      {#if of}
        <span class="whose">Dans la mémoire de {of}, pas la vôtre.</span>
      {:else if phase === 'done'}
        <span class="ok"><Icon name="check" size={15} /> Oublié : l'assistant ne le saura plus à partir du prochain message</span>
      {:else}
        <button class="btn ghost" disabled={phase === 'busy'} onclick={forget}>{phase === 'busy' ? 'Oubli…' : 'Oublier'}</button>
      {/if}
      {#if !of}<a class="see" href="{base}/memoire?scope=me&path={encodeURIComponent(r.path)}">Voir dans Mémoire</a>{/if}
    </div>
    {#if phase === 'error'}<p class="err"><Icon name="alert" size={14} /> {error}</p>{/if}
  </div>
{/if}

<style>
  .note { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px dashed color-mix(in srgb, var(--accent) 45%, transparent); background: var(--surface); font-size: 14px; }
  .note.gone .pass { text-decoration: line-through; color: var(--faint); }
  .head { display: flex; align-items: center; gap: 7px; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .head .card { text-transform: none; letter-spacing: 0; font-weight: 600; color: var(--wg-text); overflow-wrap: anywhere; }
  .head .card em { font-style: normal; font-weight: 400; color: var(--muted); }
  .head code { text-transform: none; letter-spacing: 0; font: 12px var(--mono); color: var(--muted); overflow-wrap: anywhere; }
  .lbl { margin-top: 8px; font-size: 12px; color: var(--faint); font-weight: 600; }
  .pass { margin: 6px 0 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  .pass.old { color: var(--muted); }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; margin-top: 10px; }
  .whose { font-size: 13px; color: var(--muted); }
  .see { font-size: 13px; color: var(--accent-text); }
  .ok { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--ok); }
  .err { display: flex; align-items: center; gap: 6px; margin: 8px 0 0; font-size: 13px; color: var(--danger); }
</style>
