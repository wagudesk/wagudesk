<script>
  // The assistant, for the superadmins: its memory (files or cards), the
  // team's fallback model, the skills catalogue (customer.toml [agent],
  // [llm] fallback). Saved by a commit, then the team deployed again.
  let { cfg, act, off = false } = $props()

  let memory = $state('files'), fallback = $state(''), skills = $state('off')
  // The form follows the server's values when they change, not what is typed.
  const server = $derived(JSON.stringify([cfg.settings?.memory ?? 'files', cfg.settings?.llm_fallback ?? '', cfg.agent?.skills ?? 'off']))
  $effect(() => {
    const [m, f, s] = JSON.parse(server)
    memory = m
    fallback = f
    skills = s
  })
  const models = $derived(cfg.settings?.models ?? [])
  const redeploy = "Le chat de l'équipe redémarre (une à trois minutes)."

  async function saveSettings(e) {
    e.preventDefault()
    const body = {}
    if (memory !== (cfg.settings?.memory ?? 'files')) body.memory = memory
    if (fallback !== (cfg.settings?.llm_fallback ?? '')) body.llm_fallback = fallback || null
    if (!Object.keys(body).length) return
    if (!confirm(`Enregistrer et redéployer ? ${redeploy}`)) return
    await act('config/settings', body)
  }
  async function saveSkills(e) {
    e.preventDefault()
    if (skills === (cfg.agent?.skills ?? 'off')) return
    if (!confirm(`Changer les compétences et redéployer ? ${redeploy}`)) return
    await act('config/agent', { skills })
  }
</script>

<section class="panel full" id="assistant">
  <h2>Assistant <span class="n">superadmin</span></h2>
  <form class="settings" onsubmit={saveSettings}>
    <div class="row">
      <label>Mémoire<select name="memory" bind:value={memory}><option value="files">fichiers (context.md, notes/)</option><option value="cards">fiches</option></select></label>
      <label>Modèle de secours<select name="llm_fallback" bind:value={fallback}>
        <option value="">aucun</option>
        {#each models as m (m.name)}<option value={m.name}>{m.label || m.name}</option>{/each}
      </select></label>
    </div>
    <button class="btn sm primary" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <form class="settings sep" onsubmit={saveSkills}>
    <div class="row">
      <label class="grow">Compétences (skills)<select name="skills" bind:value={skills}>
        <option value="off">désactivées</option>
        <option value="catalog">catalogue vérifié de wagudesk</option>
        <option value="import">catalogue, et import par un membre (relu avant usage)</option>
      </select></label>
    </div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">Mémoire en fiches : la mémoire de l'assistant rangée en fiches au lieu de fichiers libres. Modèle de secours : pris quand le modèle de l'équipe échoue passagèrement. Chaque changement est un commit dans <code>customer.toml</code>, puis l'équipe est redéployée.</p>
</section>
