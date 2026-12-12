<script>
  // « Machine serveur » (docs/BACKGROUND.md §6, vm-runner): the code
  // workspace of my scheduled and background tasks, on the server. Its
  // state, its disk, its background commands, and « Réinitialiser » (its
  // files deleted, after a yes in the page). Not the browser's workspace:
  // that one is the Terminal's. Shown when the team has it (app.me.server_vm).
  import { onMount } from 'svelte'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  let info = $state(null)
  let error = $state('')
  let confirming = $state(false)
  let busy = $state(false)
  let note = $state('')

  async function load() {
    try { info = await api.serverVm(); error = '' } catch (e) { error = e.message }
  }
  onMount(() => {
    load()
    const t = setInterval(load, 20000)
    return () => clearInterval(t)
  })

  async function reset() {
    busy = true; error = ''; note = ''
    try {
      await api.serverVmReset()
      note = 'Machine serveur réinitialisée : ses fichiers sont effacés, elle repartira neuve au prochain besoin.'
      confirming = false
      await load()
    } catch (e) { error = e.message }
    busy = false
  }

  const STATE = { off: 'Éteinte', booting: 'Démarre', ready: 'Allumée' }
  const size = (n) => n < 1048576 ? `${Math.max(1, Math.round(n / 1024))} Ko` : n < 1073741824 ? `${Math.round(n / 1048576)} Mo` : `${(n / 1073741824).toFixed(1).replace('.', ',')} Go`
  const m = $derived(info?.machine)
  const jobs = $derived((m?.jobs || '').split('\n').filter((l) => l.trim() && !/^no background jobs/.test(l)))
</script>

{#if info?.available}
  <section class="server">
    <h2><Icon name="terminal" size={14} /> Machine serveur</h2>
    <div class="card">
      <div class="head">
        {#if !info.connected}<span class="chip bad">Indisponible</span><span class="text">Le service de la machine serveur ne répond pas pour l'instant.</span>
        {:else}
          <span class="chip" class:on={m?.state === 'ready'}>{STATE[m?.state] ?? m?.state}</span>
          <span class="text">{#if m?.disk}{size(m.disk.used)} utilisés sur {size(m.disk.size)}{:else}Pas encore de disque : créé au premier besoin{/if}</span>
        {/if}
      </div>
      <p class="hint">L'espace de code de vos tâches planifiées et de fond, sur le serveur. Ses fichiers sont gardés d'une tâche à l'autre ; ce ne sont pas ceux du Terminal de votre navigateur (on échange par git). Elle s'éteint seule après {Math.round((m?.idle_s ?? 600) / 60)} min sans travail.</p>
      {#if jobs.length}
        <div class="jobs"><div class="lbl">Commandes de fond</div><pre>{jobs.join('\n')}</pre></div>
      {/if}
      {#if error}<p class="err">{error}</p>{/if}
      {#if note}<p class="hint">{note}</p>{/if}
      {#if info.connected && m?.disk}
        <div class="actions">
          {#if !confirming}
            <button class="btn ghost small" onclick={() => (confirming = true)}><Icon name="reset" size={13} /> Réinitialiser</button>
          {:else}
            <span class="ask">Effacer tous ses fichiers ? Ce qui n'a pas été poussé sur git sera perdu.</span>
            <button class="btn small danger" disabled={busy} onclick={reset}>Effacer</button>
            <button class="btn ghost small" disabled={busy} onclick={() => (confirming = false)}>Annuler</button>
          {/if}
        </div>
      {/if}
    </div>
  </section>
{/if}

<style>
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 18px 0 8px; display: flex; align-items: center; gap: 6px; }
  .card { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 8px; }
  .head { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .text { font-size: 14px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .hint { margin: 0; font-size: 13px; color: var(--faint); }
  .jobs .lbl { font-size: 12px; color: var(--faint); font-weight: 600; margin-bottom: 4px; }
  .jobs pre { margin: 0; padding: 8px 10px; border-radius: 8px; background: var(--wg-code-bg); color: var(--wg-code-text); font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .err { margin: 0; font-size: 13px; color: var(--danger); }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
  .ask { font-size: 13px; color: var(--ink); }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .danger { background: var(--danger); color: var(--on-accent); }
</style>
