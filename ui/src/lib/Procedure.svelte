<script>
  // A procedure in several steps (agent/src/procedure.rs, docs/BACKLOG.md
  // 06): its steps and where it stands, at the top of its thread. Its
  // confirmation is the thread's gate card (Tool.svelte); here, while it
  // waits for the owner's yes, she may change the message first: the
  // confirmation shown is then closed and a new one asked.
  import Icon from './Icon.svelte'
  import { api } from './api.js'

  // `tick`: changes when the thread moves (a message, a run), to read it again.
  let { id, tick = 0 } = $props()

  let p = $state(null)
  let editing = $state(false)
  let subject = $state('')
  let body = $state('')
  let busy = $state(false)
  let error = $state('')

  $effect(() => {
    const want = id
    void tick
    api.procedure(want).then((r) => { if (want === id) p = r }).catch(() => {})
  })

  const STATUS = { running: 'En cours', waiting: 'Attend votre accord', sending: 'Envoi en cours', sent: 'Envoyée', refused: 'Refusée', stopped: 'Arrêtée', failed: 'Échec', uncertain: 'Résultat incertain' }
  const STATE = { done: 'fait', waiting: 'en attente', running: 'en cours', failed: 'échec', refused: 'refusé', stopped: 'arrêté', stale: 'accord périmé', uncertain: 'incertain', interrupted: 'interrompu', todo: '' }

  function edit() {
    subject = p.content?.subject ?? ''
    body = p.content?.body ?? ''
    error = ''
    editing = true
  }

  async function save(e) {
    e.preventDefault()
    busy = true
    error = ''
    try {
      await api.procedureMessage(id, subject, body)
      editing = false
      p = { ...p, editable: false, status: 'running' }
    } catch (err) {
      error = err.message
    }
    busy = false
  }
</script>

{#if p}
  <div class="proc" data-status={p.status}>
    <div class="head"><Icon name="layers" size={15} /> <span>Procédure · relance d'une facture</span> <span class="chip">{STATUS[p.status] ?? p.status}</span></div>
    <ol>
      {#each p.steps as s (s.id)}
        <li data-state={s.state}>
          <span class="dot">{#if s.state === 'done'}<Icon name="check" size={13} />{:else if ['failed', 'refused', 'uncertain', 'stopped'].includes(s.state)}<Icon name="x" size={13} />{:else if s.state === 'waiting'}<Icon name="shield" size={13} />{:else if s.state === 'running'}<span class="spin"></span>{/if}</span>
          <span class="label">{s.label}</span>
          {#if STATE[s.state]}<span class="st">{STATE[s.state]}</span>{/if}
        </li>
      {/each}
    </ol>
    {#if p.status === 'uncertain'}<p class="warn"><Icon name="alert" size={14} /> Le mail a pu partir ou non : vérifiez le dossier « Envoyés » avant toute nouvelle relance. La procédure ne réessaie pas.</p>{/if}
    {#if p.editable && !editing}
      <div class="actions"><button class="btn ghost" onclick={edit}><Icon name="pencil" size={15} /> Modifier le message</button><span class="hint">Une modification annule l'accord demandé : il faudra autoriser le nouveau message.</span></div>
    {/if}
    {#if editing}
      <form onsubmit={save}>
        <label>Objet <input bind:value={subject} maxlength="200" required /></label>
        <label>Texte <textarea bind:value={body} rows="10" required spellcheck="true"></textarea></label>
        <div class="actions">
          <button class="btn" type="submit" disabled={busy}><Icon name="save" size={15} /> {busy ? 'Préparation…' : 'Préparer ce message'}</button>
          <button class="btn ghost" type="button" disabled={busy} onclick={() => (editing = false)}>Annuler</button>
        </div>
      </form>
    {/if}
    {#if error}<p class="err"><Icon name="alert" size={14} /> {error}</p>{/if}
  </div>
{/if}

<style>
  .proc { align-self: stretch; margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px solid var(--wg-line, var(--line)); background: var(--surface); font-size: 14px; display: grid; gap: 8px; }
  .head { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .chip { margin-left: auto; text-transform: none; letter-spacing: 0; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand-2, var(--sand)); color: var(--muted); }
  [data-status='sent'] .chip { background: var(--ok-soft); color: var(--ok); }
  [data-status='waiting'] .chip { background: var(--accent-soft); color: var(--accent-text); }
  [data-status='failed'] .chip, [data-status='uncertain'] .chip { background: var(--danger-soft); color: var(--danger); }
  ol { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  li { display: flex; align-items: center; gap: 8px; color: var(--faint); }
  li[data-state='done'], li[data-state='waiting'], li[data-state='running'] { color: var(--ink); }
  li[data-state='failed'], li[data-state='refused'], li[data-state='uncertain'], li[data-state='stopped'] { color: var(--danger); }
  .dot { display: inline-flex; align-items: center; justify-content: center; width: 20px; height: 20px; border-radius: 6px; border: 1px solid var(--line); flex: none; }
  li[data-state='done'] .dot { color: var(--ok); }
  li[data-state='waiting'] .dot { color: var(--accent-text); }
  .st { margin-left: auto; font-size: 12px; color: var(--muted); }
  .warn { display: flex; gap: 6px; align-items: flex-start; margin: 0; font-size: 13px; color: var(--danger); }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; }
  .hint { font-size: 12.5px; color: var(--faint); }
  form { display: grid; gap: 8px; }
  label { display: grid; gap: 4px; font-size: 13px; color: var(--muted); }
  input, textarea { width: 100%; box-sizing: border-box; padding: 7px 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--wg-bg, var(--surface)); color: var(--ink); font: 13.5px/1.5 var(--sans, inherit); }
  textarea { resize: vertical; }
  .err { display: flex; align-items: center; gap: 6px; margin: 0; font-size: 13px; color: var(--danger); }
  .spin { width: 10px; height: 10px; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
