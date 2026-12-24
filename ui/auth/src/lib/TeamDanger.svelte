<script>
  // « Zone dangereuse », for the superadmins: delete the team
  // (docs/CONTROL-PLANE.md §12.1, cp/src/team_ops.rs). The team's id typed
  // again, then a last confirmation; a backup first, then the stack
  // stopped, out of the edge and the sign-in, its keys revoked, its
  // repository archived (never deleted), its data kept 30 days.
  let { team, cp, act, busy = false } = $props()

  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)
  let open = $state(false), typed = $state('')
  $effect(() => {
    team.id
    open = false
    typed = ''
  })

  async function remove(e) {
    e.preventDefault()
    if (typed.trim() !== team.id) return
    if (!confirm(`Supprimer définitivement l'équipe ${team.name} (${team.id}) ? Son chat et ses sites seront hors ligne.`)) return
    if (await act('ops/delete', { confirm: typed.trim() })) { open = false; typed = '' }
  }
</script>

<section class="panel full danger" id="danger">
  <h2>Zone dangereuse</h2>
  {#if !open}
    <div class="row">
      <button class="btn sm danger" type="button" disabled={off} onclick={() => (open = true)}>Supprimer l'équipe…</button>
    </div>
  {:else}
    <ol class="steps">
      <li>une dernière sauvegarde (son échec arrête tout) ;</li>
      <li>la stack arrêtée, ses volumes gardés ;</li>
      <li>le chat et les sites hors ligne, les connexions retirées ;</li>
      <li>sa clé OpenRouter désactivée, ses clés de déploiement GitHub retirées ;</li>
      <li>le dépôt <code>{cp.github?.repo || `ws-${team.id}`}</code> archivé sur GitHub (jamais supprimé) ;</li>
      <li>ses données gardées 30 jours sur le serveur, puis effacées.</li>
    </ol>
    <form class="inline del" onsubmit={remove}>
      <label class="grow">Pour confirmer, tapez l'identifiant de l'équipe : <code>{team.id}</code><input name="confirm" autocomplete="off" spellcheck="false" bind:value={typed} /></label>
      <button class="btn sm danger" type="submit" disabled={off || typed.trim() !== team.id}>Supprimer l'équipe</button>
      <button class="btn sm" type="button" onclick={() => { open = false; typed = '' }}>Annuler</button>
    </form>
  {/if}
  <p class="hint">Le crédit acheté et non utilisé n'est pas repris. L'équipe disparaît de la liste dès qu'elle est hors ligne ; l'opération se termine sur le serveur (historique de l'équipe gardé avec ses données).</p>
</section>

<style>
  .panel.danger { border-color: color-mix(in srgb, var(--danger-text) 45%, var(--border)); }
  .panel.danger h2 { color: var(--danger-text); }
  .steps { margin: 6px 0 12px; padding-left: 20px; color: var(--muted); font-size: 14px; }
  form.del input { width: 100%; }
  .row { margin: 8px 0 12px; }
</style>
