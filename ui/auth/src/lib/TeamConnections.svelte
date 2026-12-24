<script>
  // The team's connections, for the superadmins: its Dolibarr (customer.toml
  // [compta] url), its DNS zones ([dns]), the browser's sites ([browser]
  // sites), its MQTT broker ([mqtt]). Their keys and passwords stay team
  // secrets (the « Secrets » panel). Saved by a commit, then the team
  // deployed again.
  let { cfg, act, off = false } = $props()

  const mods = $derived(cfg.modules ?? {})
  const list = (t) => t.split(/[\s,;]+/).map((x) => x.trim()).filter(Boolean)
  const lines = (v) => (v ?? []).join('\n')

  let url = $state(''), zones = $state(''), protectedNames = $state(''), sites = $state(''), broker = $state(''), username = $state(''), topics = $state('')
  // The forms follow the server's values when they change, not what is typed.
  const server = $derived(JSON.stringify([cfg.compta?.url ?? '', cfg.dns?.zones ?? [], cfg.dns?.protected ?? [], cfg.browser?.sites ?? [], cfg.mqtt?.url ?? '', cfg.mqtt?.username ?? '', cfg.mqtt?.topics ?? []]))
  $effect(() => {
    const [u, z, p, s, b, n, t] = JSON.parse(server)
    url = u; zones = lines(z); protectedNames = lines(p); sites = lines(s); broker = b; username = n; topics = lines(t)
  })

  const ask = (what) => confirm(`Enregistrer ${what} et redéployer ? Le chat de l'équipe redémarre (une à trois minutes).`)
  async function saveCompta(e) { e.preventDefault(); if (ask("l'adresse du Dolibarr")) await act('config/compta', { url: url.trim() }) }
  async function saveDns(e) { e.preventDefault(); if (ask('le DNS')) await act('config/dns', { provider: cfg.dns?.provider ?? 'infomaniak', zones: list(zones), protected: list(protectedNames) }) }
  async function saveBrowser(e) { e.preventDefault(); if (ask('les sites du navigateur')) await act('config/browser', { sites: list(sites) }) }
  async function saveMqtt(e) { e.preventDefault(); if (ask('le broker MQTT')) await act('config/mqtt', { url: broker.trim(), username: username.trim(), topics: topics.split('\n').map((x) => x.trim()).filter(Boolean) }) }
</script>

<section class="panel" id="compta">
  <h2>Compta</h2>
  {#if !mods.compta}<p class="hint warn">Module Compta désactivé (Réglages de l'équipe).</p>{/if}
  <form class="settings" onsubmit={saveCompta}>
    <div class="row"><label class="grow">Adresse du Dolibarr<input type="url" name="url" maxlength="300" placeholder="https://compta.atelier.ch" autocomplete="off" spellcheck="false" bind:value={url} /></label></div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">En https. Vide : retirée. La clé de l'API se renseigne dans « Secrets de l'équipe ».</p>
</section>

<section class="panel" id="dns">
  <h2>DNS <span class="n">{cfg.dns?.provider ?? 'infomaniak'}</span></h2>
  {#if !mods.dns}<p class="hint warn">Module DNS désactivé (Réglages de l'équipe).</p>{/if}
  <form class="settings" onsubmit={saveDns}>
    <div class="row">
      <label class="grow">Zones <small>(une par ligne)</small><textarea name="zones" rows="3" maxlength="3000" placeholder="atelier.ch" spellcheck="false" bind:value={zones}></textarea></label>
      <label class="grow">Noms protégés <small>(*.x : tout sous x)</small><textarea name="protected" rows="3" maxlength="6000" placeholder="www.atelier.ch" spellcheck="false" bind:value={protectedNames}></textarea></label>
    </div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">Les zones que l'assistant peut gérer ; personne ne change un nom protégé depuis l'assistant. Le domaine de wagudesk est toujours protégé.</p>
</section>

<section class="panel" id="navigateur">
  <h2>Navigateur</h2>
  {#if !mods.browser}<p class="hint warn">Module Navigateur désactivé (Réglages de l'équipe).</p>{/if}
  <form class="settings" onsubmit={saveBrowser}>
    <div class="row"><label class="grow">Sites autorisés <small>(un par ligne)</small><textarea name="sites" rows="3" maxlength="3000" placeholder={'portail.exemple.ch\n*.intranet.exemple.ch'} spellcheck="false" bind:value={sites}></textarea></label></div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">Un nom d'hôte (cet hôte seulement) ou *.domaine (ses sous-domaines), sans https:// ni chemin. Tout autre site est refusé, même par une redirection.</p>
</section>

<section class="panel" id="appareils">
  <h2>Appareils (MQTT)</h2>
  {#if !mods.mqtt}<p class="hint warn">Module Appareils désactivé (Réglages de l'équipe).</p>{/if}
  <form class="settings" onsubmit={saveMqtt}>
    <div class="row">
      <label class="grow">Broker<input type="text" name="mqtt_url" maxlength="300" placeholder="mqtts://broker.exemple.ch:8883" autocomplete="off" spellcheck="false" bind:value={broker} /></label>
      <label>Utilisateur<input type="text" name="mqtt_username" maxlength="128" autocomplete="off" spellcheck="false" bind:value={username} /></label>
    </div>
    <div class="row"><label class="grow">Sujets <small>(un par ligne ; + et # permis)</small><textarea name="topics" rows="3" maxlength="6000" placeholder={'capteurs/+/temperature\nporte/#'} spellcheck="false" bind:value={topics}></textarea></label></div>
    <button class="btn sm" type="submit" disabled={off}>Enregistrer et redéployer</button>
  </form>
  <p class="hint">En lecture seule : l'assistant écoute ces sujets, il n'écrit jamais. mqtts:// (TLS) sauf pour un broker sur le serveur. Tout vide : broker retiré. Le mot de passe se renseigne dans « Secrets de l'équipe ».</p>
</section>
