<script>
  // Self-service through wgd-cp: members (add, remove, role), the team's
  // own OpenRouter key (BYOK) and the changes' history. While a change
  // runs, the buttons wait.
  import { when } from './fmt.js'
  import { actionLabel } from './messages.js'

  let { cp, act, busy = false } = $props()

  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)
  const members = $derived(cp.members ?? [])
  const admins = $derived(members.filter((m) => m.role === 'admin').length)
  const domains = $derived(cp.domains ?? '')
  const domain = $derived((domains.split(',')[0] ?? '').trim().replace(/^@/, ''))

  let email = $state(''), name = $state(''), role = $state('member'), key = $state('')

  async function add(e) {
    e.preventDefault()
    if (await act('members', { email, name, role })) { email = ''; name = ''; role = 'member' }
  }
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
    <thead><tr><th>Membre</th><th class="hide-sm">Login</th><th>Rôle</th><th></th></tr></thead>
    <tbody>
      {#each members as m (m.email)}
        {@const last = m.role === 'admin' && admins <= 1}
        <tr>
          <td class="who">{#if m.name}{m.name}<span>{m.email}</span>{:else}{m.email}{/if}</td>
          <td class="hide-sm"><code>{m.login}</code></td>
          <td>{#if m.role === 'admin'}<span class="pill">admin</span>{:else}membre{/if}</td>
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
    <label>Rôle<select name="role" bind:value={role}><option value="member">membre</option><option value="admin">admin</option></select></label>
    <button class="btn sm primary" type="submit" disabled={off}>Ajouter</button>
  </form>
  <p class="hint">Adresses {domains} seulement. La personne se connecte ensuite avec ce compte ; le chat la reconnaît dans la minute.</p>
</section>

{#if cp.byok_possible}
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

<section class="panel full">
  <h2>Changements de l'équipe</h2>
  {#if !cp.history?.length}
    <p class="empty">Les membres ajoutés ou retirés et les changements de clé s'afficheront ici.</p>
  {:else}
    <div class="tbl"><table>
      <thead><tr><th>Date</th><th>Changement</th><th class="hide-sm">Par</th></tr></thead>
      <tbody>
        {#each cp.history as h, i (i)}
          <tr>
            <td class="when">{when(h.at)}</td>
            <td>{#if h.ok}<span class="pill pos">fait</span>{:else}<span class="pill grey">échec</span>{/if} {actionLabel(h.action)}{#if h.detail && !h.detail.startsWith('key')} · {h.detail}{/if}</td>
            <td class="hide-sm">{h.by ?? '?'}</td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  {/if}
</section>
