<script>
  // The team's sites (cp/src/sites.rs): the main one at <id>.<domain>, the
  // others at <name>-<id>.<domain>, up to the team's limit. An admin adds
  // one (a basic template the assistant then fills) or removes one (not
  // main): its folder goes by a commit in the workspace, its history stays.
  let { cp, act, off = false } = $props()

  const sites = $derived(cp.sites ?? [])
  const max = $derived(cp.sites_max ?? 3)
  const full = $derived(sites.length >= max)

  let adding = $state(false), name = $state(''), title = $state('')

  async function add(e) {
    e.preventDefault()
    if (await act('sites', { name: name.trim().toLowerCase(), title: title.trim() })) { adding = false; name = ''; title = '' }
  }
  async function remove(s) {
    if (!confirm(`Retirer le site ${s.name} (${s.url}) ? Il ne sera plus en ligne et ses propositions en cours sont abandonnées.`)) return
    const typed = prompt(`Pour confirmer, tapez le nom du site : ${s.name}`)
    if (typed?.trim() !== s.name) return
    await act('sites/remove', { name: s.name })
  }
</script>

<section class="panel full" id="sites">
  <h2>Sites <span class="n">{sites.length} sur {max}</span></h2>
  <div class="tbl"><table>
    <thead><tr><th>Site</th><th>Adresse</th><th></th></tr></thead>
    <tbody>
      {#each sites as s (s.name)}
        <tr>
          <td class="who"><code>{s.name}</code>{#if s.name === 'main'}<span>le site principal</span>{/if}</td>
          <td><a href={s.url}>{s.url.replace(/^https:\/\//, '').replace(/\/$/, '')}</a></td>
          <td class="acts">
            {#if s.name !== 'main'}
              <button class="link danger" type="button" disabled={off} onclick={() => remove(s)}>Retirer</button>
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table></div>
  {#if !adding}
    <div class="row">
      <button class="btn sm" type="button" disabled={off || full} onclick={() => (adding = true)}>Ajouter un site</button>
      {#if full}<span class="hint">Limite atteinte : un superadmin peut l'augmenter.</span>{/if}
    </div>
  {:else}
    <form class="inline add" onsubmit={add}>
      <label>Nom<input name="name" required maxlength="30" pattern="[a-z0-9]([a-z0-9\-]*[a-z0-9])?" placeholder="boutique" autocomplete="off" spellcheck="false" bind:value={name} /></label>
      <label class="grow">Titre <small>(facultatif)</small><input name="title" maxlength="80" placeholder="Le titre affiché sur le site" autocomplete="off" bind:value={title} /></label>
      <button class="btn sm primary" type="submit" disabled={off || !name}>Créer</button>
      <button class="btn sm" type="button" onclick={() => (adding = false)}>Annuler</button>
    </form>
  {/if}
  <p class="hint">Un nouveau site part d'un modèle simple ; demandez ensuite à l'assistant d'y mettre vos pages et vos textes (« sur le site boutique… »). Chaque site a ses propositions, ses aperçus et ses publications. Retirer un site le met hors ligne ; son contenu reste dans l'historique du dépôt de l'équipe.</p>
</section>
