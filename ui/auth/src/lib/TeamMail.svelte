<script>
  // The team's mailboxes, for the superadmins (customer.toml
  // [[mail.accounts]]): add, edit, remove. Their passwords stay team
  // secrets (the « Secrets » panel). Saved by a commit, then the team
  // deployed again.
  let { cfg, act, off = false } = $props()

  const accounts = $derived(cfg.mail?.accounts ?? [])
  const logins = $derived(cfg.mail?.logins ?? [])
  const on = $derived(cfg.modules?.mail ?? false)

  const blank = () => ({ id: '', email: '', name: '', owner: '', provider: 'infomaniak', imapHost: '', imapPort: 993, imapSec: 'tls', smtpHost: '', smtpPort: 465, smtpSec: 'tls', user: '', send: true, sendTo: '' })
  // The form: null (closed), or the mailbox being added ('add') or edited.
  let mode = $state(null), f = $state(blank())

  function open(a) {
    if (!a) { f = blank(); mode = 'add'; return }
    f = {
      id: a.id, email: a.email, name: a.name ?? '', owner: a.owner ?? '', provider: a.provider ?? (a.imap ? '' : 'infomaniak'),
      imapHost: a.imap?.host ?? '', imapPort: a.imap?.port ?? 993, imapSec: a.imap?.security ?? 'tls',
      smtpHost: a.smtp?.host ?? '', smtpPort: a.smtp?.port ?? 465, smtpSec: a.smtp?.security ?? 'tls',
      user: a.imap?.user ?? a.smtp?.user ?? '', send: a.send !== false, sendTo: (a.send_to ?? []).join(', '),
    }
    mode = 'edit'
  }
  const server = (host, port, security) => host.trim() ? { host: host.trim(), port: Number(port), security, ...(f.user.trim() ? { user: f.user.trim() } : {}) } : null
  async function save(e) {
    e.preventDefault()
    const own = f.provider === ''
    const account = {
      id: f.id.trim(), email: f.email.trim(), name: f.name.trim(), owner: f.owner, provider: f.provider,
      imap: own ? server(f.imapHost, f.imapPort, f.imapSec) : null,
      smtp: own && f.send ? server(f.smtpHost, f.smtpPort, f.smtpSec) : null,
      send: f.send, send_to: f.sendTo.split(/[\s,;]+/).map((x) => x.trim()).filter(Boolean),
    }
    if (!confirm(`Enregistrer la boîte ${account.id} et redéployer ? Le chat de l'équipe redémarre (une à trois minutes).`)) return
    if (await act('config/mail', { op: mode, account })) mode = null
  }
  async function remove(a) {
    if (!confirm(`Retirer la boîte ${a.id} (${a.email}) ? L'assistant n'y aura plus accès et son mot de passe est effacé. La boîte elle-même ne change pas.`)) return
    await act('config/mail', { op: 'remove', id: a.id })
  }
  const where = (a) => a.provider ? a.provider : a.imap?.host ?? '?'
</script>

<section class="panel full" id="mail">
  <h2>Mail <span class="n">{accounts.length} boîte{accounts.length > 1 ? 's' : ''}</span></h2>
  {#if !on}<p class="hint warn">Module Mail désactivé (Réglages de l'équipe) : les boîtes sont gardées, l'assistant n'y a pas accès.</p>{/if}
  {#if accounts.length}
    <div class="tbl"><table>
      <thead><tr><th>Boîte</th><th class="hide-sm">Serveur</th><th class="hide-sm">De</th><th>Mot de passe</th><th></th></tr></thead>
      <tbody>
        {#each accounts as a (a.id)}
          <tr>
            <td class="who"><code>{a.id}</code><span>{a.email}{a.send === false ? ' · lecture seule' : ''}</span></td>
            <td class="hide-sm">{where(a)}</td>
            <td class="hide-sm">{a.owner ? a.owner : "l'équipe"}</td>
            <td>{#if a.password}<span class="pill pos">enregistré</span>{:else}<span class="pill grey">absent</span>{/if}</td>
            <td class="acts">
              <button class="link" type="button" disabled={off} onclick={() => open(a)}>Modifier</button>
              <button class="link danger" type="button" disabled={off} onclick={() => remove(a)}>Retirer</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  {:else}
    <p class="empty">Aucune boîte.</p>
  {/if}

  {#if mode}
    <form class="settings sep" onsubmit={save}>
      <div class="row">
        <label>Identifiant<input type="text" name="id" required maxlength="40" pattern="[a-z0-9._\-]+" placeholder="contact" autocomplete="off" spellcheck="false" readonly={mode === 'edit'} bind:value={f.id} /></label>
        <label class="grow">Adresse<input type="email" name="email" required maxlength="254" placeholder="contact@atelier.ch" autocomplete="off" bind:value={f.email} /></label>
        <label>Nom affiché <small>(facultatif)</small><input type="text" name="name" maxlength="80" placeholder="L'Atelier" autocomplete="off" bind:value={f.name} /></label>
      </div>
      <div class="row">
        <label>Boîte de<select name="owner" bind:value={f.owner}><option value="">l'équipe</option>{#each logins as l (l)}<option value={l}>{l} (personnelle)</option>{/each}</select></label>
        <label>Fournisseur<select name="provider" bind:value={f.provider}><option value="infomaniak">Infomaniak</option><option value="gmail">Gmail</option><option value="">autre (serveurs ci-dessous)</option></select></label>
        <label class="check"><input type="checkbox" name="send" bind:checked={f.send} /> <b>Peut envoyer</b></label>
      </div>
      {#if f.provider === ''}
        <div class="row">
          <label class="grow">Serveur IMAP<input type="text" name="imap_host" required maxlength="253" placeholder="imap.exemple.ch" autocomplete="off" spellcheck="false" bind:value={f.imapHost} /></label>
          <label>Port<input type="number" name="imap_port" min="1" max="65535" required bind:value={f.imapPort} /></label>
          <label>Sécurité<select name="imap_security" bind:value={f.imapSec}><option value="tls">TLS</option><option value="starttls">STARTTLS</option></select></label>
        </div>
        {#if f.send}
          <div class="row">
            <label class="grow">Serveur SMTP<input type="text" name="smtp_host" required maxlength="253" placeholder="smtp.exemple.ch" autocomplete="off" spellcheck="false" bind:value={f.smtpHost} /></label>
            <label>Port<input type="number" name="smtp_port" min="1" max="65535" required bind:value={f.smtpPort} /></label>
            <label>Sécurité<select name="smtp_security" bind:value={f.smtpSec}><option value="tls">TLS</option><option value="starttls">STARTTLS</option></select></label>
          </div>
        {/if}
        <div class="row"><label class="grow">Identifiant de connexion <small>(si ce n'est pas l'adresse)</small><input type="text" name="user" maxlength="254" autocomplete="off" spellcheck="false" bind:value={f.user} /></label></div>
      {/if}
      {#if f.send}
        <div class="row"><label class="grow">Envoi seulement vers <small>(adresses ou @domaine, séparés par des virgules ; vide : partout)</small><input type="text" name="send_to" maxlength="1000" placeholder="@atelier.ch" autocomplete="off" spellcheck="false" bind:value={f.sendTo} /></label></div>
      {/if}
      <div class="row">
        <button class="btn sm primary" type="submit" disabled={off}>{mode === 'add' ? 'Ajouter et redéployer' : 'Enregistrer et redéployer'}</button>
        <button class="btn sm" type="button" onclick={() => (mode = null)}>Annuler</button>
      </div>
    </form>
  {:else}
    <div class="row sep"><button class="btn sm" type="button" disabled={off} onclick={() => open(null)}>Ajouter une boîte</button></div>
  {/if}
  <p class="hint">Le mot de passe d'une boîte (Gmail : un mot de passe d'application) se renseigne dans « Secrets de l'équipe » une fois la boîte ajoutée. L'identifiant ne change plus : retirez la boîte et ajoutez-la à nouveau pour le changer.</p>
</section>
