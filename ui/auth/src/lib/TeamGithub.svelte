<script>
  // The team's own GitHub: wagudesk's App installed on its org or account
  // (cp/src/gh_app.rs), and which of its repositories the assistant works
  // in (mcp-git). Adding one lists what the App sees there.
  import { get } from './api.js'
  import { errorText } from './messages.js'

  let { cp, install, act, off = false, team } = $props()

  const g = $derived(cp.github_app ?? {})
  const connected = $derived(g.installation != null)
  const repos = $derived(g.repos ?? [])

  // The add form: what the App sees (loaded when opened).
  let adding = $state(false), seen = $state(null), seenErr = $state('')
  let pick = $state(''), name = $state(''), description = $state(''), writers = $state('admin'), protectedText = $state('')

  const free = $derived((seen ?? []).filter((r) => !r.added))

  async function open() {
    adding = true; seen = null; seenErr = ''
    try {
      seen = (await get(`/api/team/${encodeURIComponent(team)}/github/repos`)).repos ?? []
      if (free.length) choose(free[0].name)
    } catch (e) {
      seenErr = e.code || 'cp'
    }
  }
  /** A repository picked: its name for the assistant and its description by default. */
  function choose(r) {
    pick = r
    const x = (seen ?? []).find((s) => s.name === r)
    name = r.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40)
    description = x?.description ?? ''
  }
  async function add(e) {
    e.preventDefault()
    const protectedList = protectedText.split(',').map((s) => s.trim()).filter(Boolean)
    if (await act('github/add', { name, repo: pick, description, writers, protected: protectedList })) { adding = false; protectedText = '' }
  }
</script>

{#if g.on}
  <section class="panel full" id="github">
    <h2>GitHub de l'équipe {#if connected}<span class="pill pos">{g.account}</span>{/if}</h2>
    {#if !connected}
      <p class="hint">Pour que l'assistant travaille dans les dépôts de votre propre organisation (ou compte) GitHub : installez l'application wagudesk et choisissez les dépôts qu'elle peut voir. Elle demande seulement la lecture et l'écriture du contenu, rien d'autre ; vous pouvez la retirer à tout moment.</p>
      {#if install}
        <a class="btn sm primary" href={install}>Connecter GitHub</a>
      {/if}
    {:else}
      {#if g.error}
        <p class="hint warn">GitHub ne donne plus accès aux dépôts : l'application a peut-être été retirée de {g.account}, ou un dépôt renommé. L'assistant ne peut plus les mettre à jour. Réinstallez l'application ou déconnectez GitHub, puis reconnectez-le. <small>({g.error})</small></p>
      {/if}
      {#if repos.length}
        <div class="tbl"><table>
          <thead><tr><th>Nom</th><th>Dépôt</th><th class="hide-sm">Écriture</th><th class="hide-sm">Protégées</th><th></th></tr></thead>
          <tbody>
            {#each repos as r (r.name)}
              <tr>
                <td class="who"><code>{r.name}</code>{#if r.description}<span>{r.description}</span>{/if}</td>
                <td><a href="https://github.com/{r.repo}" class="ghl">{r.repo}</a></td>
                <td class="hide-sm">{r.writers === 'all' ? 'tous' : 'admins'}</td>
                <td class="hide-sm">{[r.default_branch, ...(r.protected ?? [])].join(', ')}</td>
                <td class="acts">
                  <button class="link danger" type="button" disabled={off}
                    onclick={() => confirm(`Retirer ${r.name} de l'assistant ? Le dépôt reste tel quel sur GitHub.`) && act('github/remove', { name: r.name })}>Retirer</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table></div>
      {:else}
        <p class="empty">Aucun dépôt pour l'instant : ajoutez ceux où l'assistant doit travailler.</p>
      {/if}

      {#if !adding}
        <div class="row">
          <button class="btn sm" type="button" disabled={off} onclick={open}>Ajouter un dépôt</button>
        </div>
      {:else if seenErr}
        <p class="hint warn">{errorText(seenErr)}</p>
      {:else if seen === null}
        <p class="hint">Les dépôts visibles sur GitHub…</p>
      {:else if !free.length}
        <p class="hint">L'application ne voit pas d'autre dépôt.{#if install}{' '}<a href={install}>Choisir les dépôts sur GitHub</a>.{/if}</p>
      {:else}
        <form class="inline add" onsubmit={add}>
          <label class="grow">Dépôt<select name="repo" value={pick} onchange={(e) => choose(e.currentTarget.value)}>
            {#each free as r (r.name)}<option value={r.name}>{r.full_name}{r.private ? '' : ' (public)'}</option>{/each}
          </select></label>
          <label>Nom pour l'assistant<input name="name" required maxlength="40" pattern="[A-Za-z0-9_\-]+" autocomplete="off" spellcheck="false" bind:value={name} /></label>
          <label class="grow">Description<input name="description" maxlength="300" placeholder="À quoi sert ce dépôt" autocomplete="off" bind:value={description} /></label>
          <label>Écriture<select name="writers" bind:value={writers}><option value="admin">admins</option><option value="all">tous</option></select></label>
          <label>Branches protégées <small>(en plus de la principale)</small><input name="protected" maxlength="200" placeholder="release, prod" autocomplete="off" spellcheck="false" bind:value={protectedText} /></label>
          <button class="btn sm primary" type="submit" disabled={off || !name}>Ajouter</button>
          <button class="btn sm" type="button" onclick={() => (adding = false)}>Annuler</button>
        </form>
      {/if}
      <p class="hint">L'assistant lit ces dépôts et y écrit sur des branches ; la branche principale et les branches protégées ne changent jamais depuis l'assistant. Personne d'autre que l'équipe n'y a accès.{#if install}{' '}<a href={install}>Choisir les dépôts visibles sur GitHub</a>.{/if}</p>
      <form class="inline" onsubmit={(e) => { e.preventDefault(); confirm(`Déconnecter GitHub ${g.account} ? Ses dépôts sortent de l'assistant et l'application est retirée de ${g.account}. Les dépôts restent tels quels.`) && act('github/disconnect', {}) }}>
        <button class="btn sm" type="submit" disabled={off}>Déconnecter GitHub</button>
      </form>
    {/if}
  </section>
{/if}
