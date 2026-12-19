<script>
  // « Machine serveur » (docs/BACKGROUND.md §6, vm-runner): the code
  // workspace of my scheduled and background tasks (and of the
  // conversations I put on it, §6b), on the server. Its state, its disk,
  // its limits, its background commands (agent/src/vm/jobs.rs: state,
  // output, log, stop; how long they are kept), and « Réinitialiser » (its
  // files deleted, after a yes in the page). Not the browser's workspace:
  // that one is the Terminal's. Shown when the team has it (app.me.server_vm).
  import { onMount } from 'svelte'
  import { api } from './api.js'
  import { base } from './base.js'
  import { app } from './state.svelte.js'
  import Icon from './Icon.svelte'

  let info = $state(null)
  let jobs = $state(null)
  let error = $state('')
  let confirming = $state(false)
  let busy = $state(false)
  let note = $state('')
  /** The job whose output is open, with it. */
  let open = $state(null)
  let stopping = $state(null)

  async function load() {
    try { info = await api.serverVm(); error = '' } catch (e) { error = e.message }
    try { jobs = await api.serverJobs() } catch {}
    if (open) await show(open.id, true)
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

  async function show(id, again = false) {
    if (!again && open?.id === id) { open = null; return }
    try { open = await api.serverJob(id) } catch (e) { error = e.message }
  }

  async function stopJob(id) {
    busy = true; error = ''
    try { await api.serverJobStop(id); stopping = null; note = 'Commande arrêtée : son état se met à jour dans quelques secondes.' } catch (e) { error = e.message }
    busy = false
    setTimeout(load, 12000)
  }

  const STATE = { off: 'Éteinte', booting: 'Démarre', ready: 'Allumée' }
  const JOB = { running: 'En cours', done: 'Terminée', failed: 'Échec', timeout: 'Délai dépassé', stopped: 'Arrêtée', lost: 'Perdue' }
  const size = (n) => n < 1048576 ? `${Math.max(1, Math.round(n / 1024))} Ko` : n < 1073741824 ? `${Math.round(n / 1048576)} Mo` : `${(n / 1073741824).toFixed(1).replace('.', ',')} Go`
  const hm = (d) => new Date(d).toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })
  const day = (d) => new Date(d).toLocaleString('fr-FR', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })
  const min = (s) => Math.round(s / 60)
  const m = $derived(info?.machine)
  // When it stops at the latest (its maximum age), while it is on.
  const until = $derived(m?.started && m?.max_s ? new Date(new Date(m.started).getTime() + m.max_s * 1000) : null)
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
      <p class="hint">L'espace de code de vos tâches planifiées et de fond{#if app.me?.server_chat}, et des conversations que vous y passez (sélecteur du Terminal){/if}, sur le serveur. Ses fichiers sont gardés d'une tâche à l'autre ; ce ne sont pas ceux du Terminal de votre navigateur (on échange par git).</p>
      {#if m}
        <p class="hint limits">Elle s'éteint seule après {min(m.idle_s ?? 600)} min sans travail (jamais pendant une commande de fond), et au plus tard {min(m.max_s ?? 3600)} min après son démarrage{#if until && m.state !== 'off'} : à {hm(until)} cette fois{/if}. Une commande de fond s'arrête à sa durée limite, raccourcie si la machine s'éteint avant.</p>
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

    <div class="jobs">
      <h3>Commandes de fond</h3>
      <p class="hint keep">Lancées par l'assistant sur cette machine, elles continuent page fermée ; vous êtes prévenu à la fin. Chacune est gardée {jobs?.keep_days ?? 14} jours avec la fin de sa sortie (64 Ko) ; les fichiers qu'elle écrit restent sur la machine jusqu'à sa réinitialisation.</p>
      {#if jobs?.jobs?.length}
        <ul>
          {#each jobs.jobs as j (j.id)}
            <li class="job">
              <div class="line">
                <span class="chip" class:on={j.state === 'running'} class:ok={j.state === 'done'} class:bad={['failed', 'timeout', 'lost'].includes(j.state)}>{JOB[j.state] ?? j.state}</span>
                <span class="desc">{j.description}</span>
              </div>
              <div class="meta">
                Lancée {day(j.started)}{#if j.thread}{' '}depuis <a href="{base}/t/{j.thread}">{j.thread_title || 'une conversation'}</a>{/if}
                · {#if j.state === 'running'}limite à {hm(j.deadline)}{:else}{j.summary}{/if}
                · gardée jusqu'au {new Date(j.keep_until).toLocaleDateString('fr-FR', { day: 'numeric', month: 'short' })}
              </div>
              <div class="actions">
                <button class="btn ghost small" onclick={() => show(j.id)}><Icon name="terminal" size={13} /> {open?.id === j.id ? 'Masquer la sortie' : 'Sortie'}</button>
                <a class="btn ghost small" href="{base}/api/v1/vm/jobs/{j.id}/log" download>Journal</a>
                {#if j.state === 'running'}
                  {#if stopping !== j.id}
                    <button class="btn ghost small" onclick={() => (stopping = j.id)}>Arrêter</button>
                  {:else}
                    <span class="ask">Arrêter cette commande ?</span>
                    <button class="btn small danger" disabled={busy} onclick={() => stopJob(j.id)}>Arrêter</button>
                    <button class="btn ghost small" disabled={busy} onclick={() => (stopping = null)}>Annuler</button>
                  {/if}
                {/if}
              </div>
              {#if open?.id === j.id}
                <div class="cmd"><span class="lbl">Commande</span><code>{open.command}</code></div>
                <pre>{open.output || (open.state === 'running' ? 'Pas encore de sortie (ou machine en cours de démarrage).' : 'Aucune sortie.')}</pre>
              {/if}
            </li>
          {/each}
        </ul>
      {:else if jobs}
        <p class="hint">Aucune commande de fond pour l'instant.</p>
      {/if}
    </div>
  </section>
{/if}

<style>
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 18px 0 8px; display: flex; align-items: center; gap: 6px; }
  h3 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 14px 0 6px; }
  .card { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 8px; }
  .head { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .text { font-size: 14px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .chip { flex: none; font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on, .chip.ok { background: var(--ok-soft); color: var(--ok); }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .hint { margin: 0; font-size: 13px; color: var(--faint); }
  .keep { margin-bottom: 8px; }
  .err { margin: 0; font-size: 13px; color: var(--danger); }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
  .ask { font-size: 13px; color: var(--ink); }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  a.small { display: inline-flex; align-items: center; text-decoration: none; }
  .danger { background: var(--danger); color: var(--on-accent); }
  .jobs ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .job { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 8px 12px; display: grid; gap: 6px; min-width: 0; }
  .line { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .desc { font-size: 14px; color: var(--ink); overflow-wrap: anywhere; }
  .meta { font-size: 12px; color: var(--faint); overflow-wrap: anywhere; }
  .meta a { color: inherit; }
  .cmd { font-size: 12px; color: var(--muted); display: flex; gap: 6px; min-width: 0; }
  .cmd .lbl { font-weight: 600; flex: none; }
  .cmd code { font-family: var(--mono); overflow-wrap: anywhere; }
  pre { margin: 0; padding: 8px 10px; border-radius: 8px; background: var(--wg-code-bg); color: var(--wg-code-text); font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; max-height: 320px; overflow: auto; }
</style>
