<script>
  // Self-service through wgd-cp: members (add, remove, role, their GitHub
  // account: a collaborator of the team's repo), the team's own OpenRouter
  // key (BYOK) and the changes' history. While a change runs, the buttons
  // wait.
  import Icon from '#lib/Icon.svelte'
  import { when } from './fmt.js'
  import { actionLabel } from './messages.js'
  import TeamGithub from './TeamGithub.svelte'
  import TeamSites from './TeamSites.svelte'
  import TeamAi from './TeamAi.svelte'

  let { cp, act, busy = false, install = null, team = '' } = $props()

  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)
  const members = $derived(cp.members ?? [])
  const admins = $derived(members.filter((m) => m.role === 'admin').length)
  const domains = $derived(cp.domains ?? '')
  const domain = $derived((domains.split(',')[0] ?? '').trim().replace(/^@/, ''))
  const repo = $derived(cp.github?.repo ?? '')

  let email = $state(''), name = $state(''), role = $state('member'), github = $state(''), key = $state('')
  // The member whose GitHub account is being edited, and the field.
  let editing = $state(''), gh = $state('')

  async function add(e) {
    e.preventDefault()
    if (await act('members', { email, name, role, github: github.trim() })) { email = ''; name = ''; role = 'member'; github = '' }
  }
  function edit(m) {
    editing = m.email
    gh = m.github ?? ''
  }
  async function saveGh(e, m) {
    e.preventDefault()
    if (await act('members/github', { email: m.email, github: gh.trim() })) editing = ''
  }
  // The team's secrets (write only): the slot being replaced, its value.
  const secrets = $derived(cp.secrets ?? [])
  const slotId = (x) => `${x.kind}:${x.account ?? ''}`
  let replacing = $state(''), secret = $state('')
  // The team's history: the last 8 changes, all on demand.
  let all = $state(false)
  async function saveSecret(e, x) {
    e.preventDefault()
    const value = secret
    secret = ''
    if (await act('secrets', { kind: x.kind, account: x.account ?? '', value })) replacing = ''
  }
  const slotName = (x) => x.kind === 'mail' ? `Boîte ${x.account}` : x.kind === 'dns' ? 'Jeton DNS' : x.kind === 'telegram' ? 'Jeton du bot Telegram' : x.kind === 'mqtt' ? 'Mot de passe du broker MQTT' : 'Clé Dolibarr (compta)'
  const slotWhat = (x) => x.kind === 'mail' ? (x.label + (x.owner ? ` · de ${x.owner}` : " · de l'équipe")) : x.label

  async function setKey(e) {
    e.preventDefault()
    const k = key
    key = ''
    await act('byok', { key: k })
  }
</script>

<section class="panel full" id="membres">
  <h2>Membres <span class="n">{members.length} · {admins} admin{admins > 1 ? 's' : ''}</span></h2>
  <div class="tbl"><table>
    <thead><tr><th>Membre</th><th class="hide-sm">Login</th><th>Rôle</th><th>GitHub</th><th></th></tr></thead>
    <tbody>
      {#each members as m (m.email)}
        {@const last = m.role === 'admin' && admins <= 1}
        <tr>
          <td class="who">{#if m.name}{m.name}<span>{m.email}</span>{:else}{m.email}{/if}</td>
          <td class="hide-sm"><code>{m.login}</code></td>
          <td>{#if m.role === 'admin'}<span class="pill">admin</span>{:else}membre{/if}</td>
          <td class="gh">
            {#if editing === m.email}
              <form class="ghedit" onsubmit={(e) => saveGh(e, m)}>
                <input name="github" aria-label="Compte GitHub" placeholder="identifiant" maxlength="39" autocomplete="off" spellcheck="false" bind:value={gh} />
                <button class="link" type="submit" disabled={off}>OK</button>
                <button class="link" type="button" onclick={() => (editing = '')}>Annuler</button>
              </form>
            {:else if m.github}
              <a href="https://github.com/{m.github}" class="ghl">{m.github}</a>
              {#if m.github_state === 'member'}<span class="pill pos" title="Collaborateur de {repo}">accès</span>
              {:else if m.github_state === 'invited'}<span class="pill grey" title="GitHub a envoyé l'invitation par e-mail ; elle attend d'être acceptée">invité</span>{/if}
              <button class="link" type="button" disabled={off} title="Changer de compte GitHub" onclick={() => edit(m)}><Icon name="sliders" size={14} /></button>
            {:else}
              <button class="link" type="button" disabled={off} onclick={() => edit(m)}>Ajouter</button>
            {/if}
          </td>
          <td class="acts">
            <button class="link" type="button" disabled={last || off} title={last ? "Le dernier administrateur reste administrateur" : undefined}
              onclick={() => act('members/role', { email: m.email, role: m.role === 'admin' ? 'member' : 'admin' })}>{m.role === 'admin' ? 'Retirer admin' : 'Rendre admin'}</button>
            <button class="link danger" type="button" disabled={last || off}
              onclick={() => confirm(`Retirer ${m.name || m.email} de l'équipe ?`) && act('members/remove', { email: m.email })}>Retirer</button>
          </td>
        </tr>
      {/each}
    </tbody>
  </table></div>
  <form class="inline add" onsubmit={add}>
    <label class="grow">E-mail<input type="email" name="email" required maxlength="254" placeholder="prenom@{domain}" autocomplete="off" bind:value={email} /></label>
    <label class="grow">Nom<input type="text" name="name" required maxlength="80" placeholder="Prénom Nom" autocomplete="off" bind:value={name} /></label>
    <label>GitHub <small>(facultatif)</small><input type="text" name="github" maxlength="39" placeholder="identifiant" autocomplete="off" spellcheck="false" bind:value={github} /></label>
    <label>Rôle<select name="role" bind:value={role}><option value="member">membre</option><option value="admin">admin</option></select></label>
    <button class="btn sm primary" type="submit" disabled={off}>Ajouter</button>
  </form>
  <p class="hint">N'importe quelle adresse. La personne se connecte ensuite avec ce compte ; le chat la reconnaît dans la minute.{#if repo}{' '}Avec un compte GitHub, elle est invitée sur <a href="https://github.com/{repo}">{repo}</a> (écriture) ; retirée de l'équipe, elle perd cet accès.{/if}</p>
  {#if cp.github?.error}<p class="hint warn">GitHub : la dernière mise à jour des accès n'a pas abouti ({cp.github.error}).</p>{/if}
</section>

<TeamSites {cp} {act} {off} />
<TeamGithub {cp} {install} {act} {off} {team} />

{#if cp.ai?.allowed}
  <!-- Allowed by a superadmin: the team's own AI providers, in place of the older single key. -->
  <TeamAi {cp} {act} {off} {team} />
{:else if cp.endpoint}
  <section class="panel">
    <h2>Modèle IA <span class="pill pos">celui de l'équipe</span></h2>
    <p class="hint">L'assistant utilise le point d'accès de l'équipe : <b>{cp.endpoint.host}</b>, modèle <b>{cp.endpoint.model}</b>. Les messages, pièces jointes et résultats d'outils partent là et nulle part ailleurs : s'il ne répond pas, l'assistant s'arrête au lieu de changer de fournisseur. Pas de crédit wagudesk ; {cp.endpoint.vision === false ? "ce modèle ne lit pas les images." : cp.endpoint.vision ? 'il lit les images.' : 'lecture des images non vérifiée.'} Pour le changer, demandez à wagudesk.</p>
  </section>
{:else if cp.byok_possible}
  {#if cp.byok}
    <section class="panel">
      <h2>Clé OpenRouter <span class="pill pos">celle de l'équipe</span></h2>
      <p class="hint">L'assistant utilise la clé OpenRouter de l'équipe : les dépenses sont sur son compte OpenRouter, sans crédit wagudesk ni limite fixée ici. La clé n'est jamais réaffichée.</p>
      <form class="inline" onsubmit={setKey}>
        <label class="grow">Remplacer par<input type="password" name="key" required placeholder="sk-or-…" autocomplete="off" spellcheck="false" bind:value={key} /></label>
        <button class="btn sm" type="submit" disabled={off}>Remplacer</button>
      </form>
      <form class="inline" onsubmit={(e) => { e.preventDefault(); act('byok/remove', {}) }}>
        <button class="btn sm" type="submit" disabled={off}>Revenir au crédit wagudesk</button>
      </form>
    </section>
  {:else}
    <section class="panel">
      <h2>Votre propre clé OpenRouter</h2>
      <p class="hint">Pour payer l'IA directement à OpenRouter : l'assistant utilise alors la clé de l'équipe, sans crédit wagudesk (ni limite, ni packs). Elle est vérifiée auprès d'OpenRouter, gardée chiffrée et jamais réaffichée.</p>
      <form class="inline" onsubmit={setKey}>
        <label class="grow">Clé OpenRouter<input type="password" name="key" required placeholder="sk-or-…" autocomplete="off" spellcheck="false" bind:value={key} /></label>
        <button class="btn sm primary" type="submit" disabled={off}>Utiliser cette clé</button>
      </form>
    </section>
  {/if}
{/if}

{#if secrets.length}
  <section class="panel full" id="secrets">
    <h2>Secrets de l'équipe <span class="n">écriture seule</span></h2>
    <div class="tbl"><table>
      <thead><tr><th>Secret</th><th class="hide-sm">Pour</th><th>État</th><th></th></tr></thead>
      <tbody>
        {#each secrets as x (slotId(x))}
          <tr>
            <td>{slotName(x)}</td>
            <td class="hide-sm">{slotWhat(x)}</td>
            <td>{#if x.set}<span class="pill pos">enregistré</span>{:else}<span class="pill grey">absent</span>{/if}</td>
            <td class="acts">
              {#if replacing === slotId(x)}
                <form class="ghedit" onsubmit={(e) => saveSecret(e, x)}>
                  <input type="password" name="secret" aria-label="Nouvelle valeur" required maxlength="4096" autocomplete="new-password" spellcheck="false" bind:value={secret} />
                  <button class="link" type="submit" disabled={off}>Enregistrer</button>
                  <button class="link" type="button" onclick={() => { replacing = ''; secret = '' }}>Annuler</button>
                </form>
              {:else}
                <button class="link" type="button" disabled={off} onclick={() => { replacing = slotId(x); secret = '' }}>{x.set ? 'Remplacer' : 'Renseigner'}</button>
                {#if x.set}
                  <button class="link danger" type="button" disabled={off}
                    onclick={() => confirm(`Supprimer « ${slotName(x)} » ? L'assistant n'y aura plus accès.`) && act('secrets/remove', { kind: x.kind, account: x.account ?? '' })}>Supprimer</button>
                {/if}
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table></div>
    <p class="hint">Mots de passe des boîtes mail (Gmail : un mot de passe d'application), jeton de l'API DNS, clé de l'API Dolibarr. Gardés chiffrés et jamais réaffichés : on peut seulement les remplacer ou les supprimer. Le service concerné redémarre ensuite (quelques secondes). Les boîtes et le domaine eux-mêmes se règlent avec wagudesk.</p>
  </section>
{/if}

<section class="panel full">
  <h2>Changements de l'équipe</h2>
  {#if !cp.history?.length}
    <p class="empty">Les membres ajoutés ou retirés et les changements de clé s'afficheront ici.</p>
  {:else}
    <div class="tbl"><table>
      <thead><tr><th>Date</th><th>Changement</th><th class="hide-sm">Par</th></tr></thead>
      <tbody>
        {#each all ? cp.history : cp.history.slice(0, 8) as h, i (i)}
          <tr>
            <td class="when">{when(h.at)}</td>
            <td>{#if h.ok}<span class="pill pos">fait</span>{:else}<span class="pill grey">échec</span>{/if} {actionLabel(h.action)}{#if h.detail && !h.detail.startsWith('key')}{' · '}{h.detail}{/if}</td>
            <td class="hide-sm">{h.by ?? '?'}</td>
          </tr>
        {/each}
      </tbody>
    </table></div>
    {#if cp.history.length > 8}
      <div class="more"><button class="link" type="button" onclick={() => (all = !all)}>{all ? 'Afficher les derniers' : `Tout afficher (${cp.history.length})`}</button></div>
    {/if}
  {/if}
</section>
