<script>
  // Sign-in, for the superadmins: the team's usual e-mail domains
  // (customer.toml sso_domain, information only) and each member's
  // password (`wgd set-password`: kept in the vault, then the sign-ins
  // resynchronised). A generated password is shown once, here, to the
  // superadmin who asked; a typed one is never shown back.
  let { cfg, act, off = false } = $props()

  const s = $derived(cfg.signin ?? {})
  const members = $derived(s.members ?? [])
  const min = $derived(s.min ?? 16)

  let domains = $state('')
  const server = $derived(JSON.stringify(s.domains ?? []))
  $effect(() => { domains = JSON.parse(server).join(', ') })

  // The member whose password is being typed, the field, and a generated
  // password shown once.
  let setting = $state(''), pw = $state(''), shown = $state(null), copied = $state(false)

  async function saveDomains(e) {
    e.preventDefault()
    const list = domains.split(/[\s,;]+/).map((x) => x.trim().replace(/^@/, '').toLowerCase()).filter(Boolean)
    await act('config/signin', { domains: list })
  }
  async function setPw(e, m) {
    e.preventDefault()
    const value = pw
    pw = ''
    if (await act('config/password', { login: m.login, password: value })) setting = ''
  }
  async function generate(m) {
    if (!confirm(`Générer un nouveau mot de passe pour ${m.name || m.login} ? ${m.password ? "L'ancien ne marchera plus." : ''}`)) return
    shown = null; copied = false; setting = ''
    const r = await act('config/password', { login: m.login, generate: true })
    if (r?.password) shown = { login: m.login, password: r.password }
  }
  async function copy() {
    try { await navigator.clipboard.writeText(shown.password); copied = true } catch { copied = false }
  }
</script>

<section class="panel full" id="connexion">
  <h2>Connexion <span class="n">superadmin</span></h2>
  <form class="settings" onsubmit={saveDomains}>
    <div class="row">
      <label class="grow">Domaines e-mail habituels <small>(séparés par des virgules)</small><input type="text" name="domains" maxlength="600" placeholder="atelier.ch" autocomplete="off" spellcheck="false" bind:value={domains} /></label>
    </div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer</button>
  </form>
  <p class="hint">Les domaines servent d'exemple sur les pages : tout membre listé se connecte, quelle que soit son adresse.</p>

  {#if shown}
    <div class="once" role="status">
      <p>Nouveau mot de passe de <code>{shown.login}</code>, affiché <b>une seule fois</b> : transmettez-le à la personne par un canal sûr.</p>
      <code class="pw">{shown.password}</code>
      <div class="row">
        <button class="btn sm" type="button" onclick={copy}>{copied ? 'Copié' : 'Copier'}</button>
        <button class="btn sm" type="button" onclick={() => { shown = null; copied = false }}>C'est noté, masquer</button>
      </div>
    </div>
  {/if}

  <div class="tbl"><table>
    <thead><tr><th>Membre</th><th class="hide-sm">Login</th><th>Mot de passe</th><th></th></tr></thead>
    <tbody>
      {#each members as m (m.login)}
        <tr>
          <td class="who">{#if m.name}{m.name}<span>{m.email}</span>{:else}{m.email}{/if}</td>
          <td class="hide-sm"><code>{m.login}</code></td>
          <td>{#if m.password}<span class="pill pos">défini</span>{:else}<span class="pill grey">aucun</span>{/if}</td>
          <td class="acts">
            {#if setting === m.login}
              <form class="ghedit" onsubmit={(e) => setPw(e, m)}>
                <input type="password" name="password" aria-label="Nouveau mot de passe" required minlength={min} maxlength="200" autocomplete="new-password" spellcheck="false" bind:value={pw} />
                <button class="link" type="submit" disabled={off}>Enregistrer</button>
                <button class="link" type="button" onclick={() => { setting = ''; pw = '' }}>Annuler</button>
              </form>
            {:else}
              <button class="link" type="button" disabled={off} onclick={() => { setting = m.login; pw = '' }}>Définir</button>
              <button class="link" type="button" disabled={off} onclick={() => generate(m)}>Générer</button>
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table></div>
  {#if !s.password_signin}<p class="hint warn">La connexion par mot de passe est désactivée sur ce serveur (wagudesk.toml [auth] password) : le mot de passe est gardé, mais la page de connexion ne le propose pas.</p>{/if}
  <p class="hint">{min} caractères au moins. Gardé chiffré, jamais réaffiché ; les connexions de l'équipe sont ensuite resynchronisées (quelques secondes).</p>
</section>
