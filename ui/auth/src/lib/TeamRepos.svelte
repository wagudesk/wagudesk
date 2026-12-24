<script>
  // The team's code repositories in wagudesk's GitHub org, for the
  // superadmins (customer.toml [[git.repos]], a deploy key each, made by
  // the deploy): add, edit, remove. Those on the team's own GitHub are its
  // « GitHub de l'équipe » panel's.
  let { cfg, act, off = false } = $props()

  const repos = $derived(cfg.repos?.list ?? [])
  const org = $derived(cfg.repos?.org ?? '')
  const theirs = $derived(cfg.repos?.theirs ?? 0)

  const blank = () => ({ name: '', github: '', description: '', branch: 'main', protectedText: '', writers: 'admin', create: true })
  let mode = $state(null), f = $state(blank())

  function open(r) {
    if (!r) { f = blank(); mode = 'add'; return }
    f = { name: r.name, github: r.github ?? '', description: r.description ?? '', branch: r.default_branch ?? 'main', protectedText: (r.protected ?? []).join(', '), writers: r.writers ?? 'admin', create: r.create_branches !== false }
    mode = 'edit'
  }
  async function save(e) {
    e.preventDefault()
    const repo = {
      name: f.name.trim(), github: f.github.trim(), description: f.description.trim(), default_branch: f.branch.trim() || 'main',
      protected: f.protectedText.split(/[\s,;]+/).map((x) => x.trim()).filter(Boolean), writers: f.writers, create_branches: f.create,
    }
    if (!confirm(`Enregistrer le dépôt ${repo.name} et redéployer ? Le chat de l'équipe redémarre (une à trois minutes).`)) return
    if (await act('config/repos', { op: mode, repo })) mode = null
  }
  async function remove(r) {
    if (!confirm(`Retirer ${r.name} de l'assistant ? Le dépôt reste tel quel sur GitHub.`)) return
    await act('config/repos', { op: 'remove', name: r.name })
  }
</script>

<section class="panel full" id="depots">
  <h2>Dépôts de code <span class="n">{org}</span></h2>
  {#if repos.length}
    <div class="tbl"><table>
      <thead><tr><th>Nom</th><th class="hide-sm">Dépôt</th><th class="hide-sm">Écriture</th><th class="hide-sm">Protégées</th><th></th></tr></thead>
      <tbody>
        {#each repos as r (r.name)}
          <tr>
            <td class="who"><code>{r.name}</code>{#if r.description}<span>{r.description}</span>{/if}</td>
            <td class="hide-sm">{org}/{r.github || r.name}</td>
            <td class="hide-sm">{r.writers === 'all' ? 'tous' : 'admins'}{r.create_branches === false ? ', sans nouvelles branches' : ''}</td>
            <td class="hide-sm">{[r.default_branch, ...(r.protected ?? [])].join(', ')}</td>
            <td class="acts">
              <button class="link" type="button" disabled={off} onclick={() => open(r)}>Modifier</button>
              <button class="link danger" type="button" disabled={off} onclick={() => remove(r)}>Retirer</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  {:else}
    <p class="empty">Aucun dépôt de {org} pour l'assistant.</p>
  {/if}

  {#if mode}
    <form class="settings sep" onsubmit={save}>
      <div class="row">
        <label>Nom pour l'assistant<input type="text" name="name" required maxlength="40" pattern="[A-Za-z0-9_\-]+" autocomplete="off" spellcheck="false" readonly={mode === 'edit'} bind:value={f.name} /></label>
        <label>Dépôt sur GitHub <small>(vide : le même nom)</small><input type="text" name="github" maxlength="100" placeholder={f.name} autocomplete="off" spellcheck="false" bind:value={f.github} /></label>
        <label>Branche principale<input type="text" name="default_branch" maxlength="100" autocomplete="off" spellcheck="false" bind:value={f.branch} /></label>
      </div>
      <div class="row">
        <label class="grow">Description<input type="text" name="description" maxlength="300" placeholder="À quoi sert ce dépôt" autocomplete="off" bind:value={f.description} /></label>
        <label>Branches protégées <small>(en plus de la principale)</small><input type="text" name="protected" maxlength="300" placeholder="release, prod" autocomplete="off" spellcheck="false" bind:value={f.protectedText} /></label>
        <label>Écriture<select name="writers" bind:value={f.writers}><option value="admin">admins</option><option value="all">tous</option></select></label>
      </div>
      <label class="check"><input type="checkbox" name="create_branches" bind:checked={f.create} /> <b>L'assistant peut créer des branches</b></label>
      <div class="row">
        <button class="btn sm primary" type="submit" disabled={off}>{mode === 'add' ? 'Ajouter et redéployer' : 'Enregistrer et redéployer'}</button>
        <button class="btn sm" type="button" onclick={() => (mode = null)}>Annuler</button>
      </div>
    </form>
  {:else}
    <div class="row sep"><button class="btn sm" type="button" disabled={off} onclick={() => open(null)}>Ajouter un dépôt</button></div>
  {/if}
  <p class="hint">Un dépôt de l'organisation {org} (il doit y exister) : le redéploiement lui crée une clé de déploiement. La branche principale et les branches protégées ne changent jamais depuis l'assistant.{#if theirs}{' '}{theirs} dépôt{theirs > 1 ? 's' : ''} sur le GitHub de l'équipe : voir « GitHub de l'équipe ».{/if}</p>
</section>
