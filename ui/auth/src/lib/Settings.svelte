<script>
  // A team's settings, for the superadmins (wgd-cp): its name, its modules
  // and its monthly AI allowance. Saved by a commit in customer.toml, then
  // the team's stack deployed again (a task of a few minutes).
  let { team, cp, act, busy = false } = $props()

  const MODULES = [
    ['code', 'Espace de code', 'la VM dans le chat (Terminal, Fichiers)'],
    ['runner', 'VM serveur', 'l\'espace de code des tâches planifiées et de fond, sur le serveur (son CPU et sa mémoire)'],
    ['runner_chat', 'VM serveur dans les conversations', 'chaque membre peut choisir, conversation par conversation, la VM serveur au lieu de celle du navigateur (exige « VM serveur »)'],
    ['mail', 'Mail', 'les boîtes de customer.toml (mots de passe : « Secrets »)'],
    ['dns', 'DNS', 'les zones de customer.toml (jeton : « Secrets »)'],
    ['compta', 'Compta', 'le Dolibarr de l\'équipe (clé : « Secrets »)'],
    ['browser', 'Navigateur', 'l\'assistant lit les portails de customer.toml [browser] sites ; la personne se connecte elle-même'],
    ['procedures', 'Procédures', 'relance d\'une facture en plusieurs étapes, envoyée seulement après l\'accord de la personne (exige « Mail » et « Compta »)'],
    ['telegram', 'Telegram', 'le bot de l\'équipe : parler à l\'assistant et recevoir ses notifications dans Telegram (jeton : « Secrets »)'],
    ['voice', 'Dictée', 'notes vocales transcrites dans le champ du chat, à relire avant envoi (un modèle audio, sur le crédit IA de l\'équipe ; l\'audio n\'est pas gardé)'],
    ['routines', 'Routines', 'des suites de lectures (compta, mail, DNS, site…) écrites une fois et faites sans le modèle entre les étapes, avec les droits et les confirmations de la personne'],
    ['api', 'Accès API', 'chaque membre peut créer un jeton personnel pour piloter ses conversations depuis un terminal ou un script (page « Accès API » du chat)'],
    ['mqtt', 'Appareils (MQTT)', 'le broker MQTT de l\'équipe, en lecture seule : un message d\'un appareil devient une notification ou une tâche (adresse et sujets : customer.toml [mqtt] ; mot de passe : « Secrets »)'],
    ['trajectories', 'Export pour l\'évaluation', 'chacun peut télécharger des conversations choisies, relues et masquées, pour comparer des modèles (noté au journal)'],
    ['shot', 'Captures d\'écran', 'l\'assistant voit les pages publiées des sites de l\'équipe (navigateur partagé du serveur, à installer une fois : docs/deploy.md)'],
  ]
  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)

  let name = $state(''), mods = $state({}), monthly = $state(null), sitesMax = $state(null), byok = $state(false)
  // The form follows the team when its values change on the server (another
  // team picked, or saved), not on every reload of the page's data (every
  // 2 s while a task runs): what is being typed stays.
  const server = $derived(JSON.stringify([team.id, cp.name ?? team.name, cp.modules ?? {}, cp.monthly_usd ?? null, cp.sites_max_set ?? null, cp.ai?.allowed ?? false]))
  $effect(() => {
    const [, n, m, x, sm, b] = JSON.parse(server)
    name = n
    mods = { ...m }
    monthly = x
    sitesMax = sm
    byok = b
  })

  async function save(e) {
    e.preventDefault()
    const body = {}
    if (name.trim() !== (cp.name ?? team.name)) body.name = name.trim()
    const changed = Object.fromEntries(Object.entries(mods).filter(([k, v]) => v !== cp.modules?.[k]))
    if (Object.keys(changed).length) body.modules = changed
    // A number input binds a number (or null when empty).
    const m = monthly == null ? '' : String(monthly).trim()
    const cur = cp.monthly_usd != null ? String(cp.monthly_usd) : ''
    if (m !== cur) body.monthly_usd = m === '' ? null : Number(m)
    const sm = sitesMax == null ? '' : String(sitesMax).trim()
    const smCur = cp.sites_max_set != null ? String(cp.sites_max_set) : ''
    if (sm !== smCur) body.sites_max = sm === '' ? null : Number(sm)
    if (byok !== (cp.ai?.allowed ?? false)) body.byok = byok
    if (!Object.keys(body).length) return
    if (!confirm(`Enregistrer et redéployer ${team.name} ? Le chat de l'équipe redémarre (une à trois minutes).`)) return
    await act('settings', body)
  }
</script>

<section class="panel full" id="reglages">
  <h2>Réglages de l'équipe <span class="n">superadmin</span></h2>
  <form class="settings" onsubmit={save}>
    <div class="row">
      <label class="grow">Nom<input type="text" name="name" required maxlength="80" bind:value={name} /></label>
      <label>Forfait IA mensuel ($)<input type="number" name="monthly" min="1" max="1000" step="any" placeholder="par défaut" bind:value={monthly} /></label>
      <label>Sites au plus<input type="number" name="sites_max" min="1" max="20" step="1" placeholder="par défaut (3)" bind:value={sitesMax} /></label>
    </div>
    <fieldset class="mods">
      <legend>IA</legend>
      <label class="check"><input type="checkbox" name="byok" bind:checked={byok} /> <b>BYOK autorisé</b> <small>les admins de l'équipe configurent leurs propres fournisseurs d'IA (« Modèles IA » sur la page d'équipe), sans crédit wagudesk ; décoché : retour immédiat au crédit wagudesk, leurs fournisseurs restent enregistrés{#if cp.ai?.active} · <b>en ce moment sur les fournisseurs de l'équipe</b>{/if}</small></label>
    </fieldset>
    <fieldset class="mods">
      <legend>Modules</legend>
      {#each MODULES as [k, label, what] (k)}
        <label class="check"><input type="checkbox" name={k} bind:checked={mods[k]} /> <b>{label}</b> <small>{what}</small></label>
      {/each}
    </fieldset>
    <button class="btn sm primary" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">Changé par un commit dans <code>customer.toml</code> (dépôt de l'équipe), puis la stack est redéployée avec les images qu'elle a déjà. Forfait vide : celui de wagudesk.toml. Sites : le site principal compris.</p>
</section>
