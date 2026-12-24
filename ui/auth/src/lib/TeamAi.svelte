<script>
  // The team's own AI providers (wgd-cp, cp/src/team_llm.rs), when a
  // superadmin allowed them: the providers (a preset or any OpenAI-compatible
  // server, its key checked then never shown again), and for each usage a
  // provider and a model picked from the provider's own list (fetched by the
  // server with the stored key), with what the model can do.
  import { untrack } from 'svelte'
  import { get } from './api.js'
  import { errorText, failure } from './messages.js'
  import { when } from './fmt.js'

  let { cp, act, off = false, team } = $props()

  const ai = $derived(cp.ai ?? {})
  const presets = $derived(ai.presets ?? [])
  const providers = $derived(ai.providers ?? [])
  const presetOf = (k) => presets.find((p) => p.kind === k) ?? {}

  // [usage, label, what it is for, the capability it needs]
  const USAGES = [
    ['chat', 'Conversation', 'le modèle principal ; il doit appeler des outils', 'tools'],
    ['images', 'Images', 'lit les images jointes et les captures', 'vision'],
    ['dictation', 'Dictée', 'transcrit les notes vocales du chat', 'audio'],
    ['tasks', 'Tâches', "les modèles qu'une tâche planifiée ou un sous-agent peut choisir ; outils requis", 'tools'],
    ['fallback', 'Secours', 'prend le relais quand le modèle principal échoue ; outils requis', 'tools'],
  ]
  const CAPS = [['tools', 'outils'], ['vision', 'images'], ['audio', 'audio']]

  // ---- adding a provider: a preset tile, then its form ----
  let adding = $state(false), kind = $state(''), pid = $state(''), key = $state(''), url = $state(''), region = $state(''), apiVersion = $state('')
  const chosen = $derived(presetOf(kind))
  function pick(k) {
    kind = k
    let base = k === 'openai-compatible' ? 'local' : k, n = 2, id = base
    while (providers.some((p) => p.id === id)) id = `${base}-${n++}`
    pid = id; key = ''; url = ''; region = ''; apiVersion = ''
  }
  async function addProvider(e) {
    e.preventDefault()
    const k = key
    key = ''
    if (await act('ai/providers', { id: pid.trim().toLowerCase(), kind, url: url.trim(), region: region.trim(), api_version: apiVersion.trim(), key: k })) { adding = false; kind = '' }
  }

  // ---- changing a provider's key ----
  let rekey = $state(''), newKey = $state('')
  async function saveKey(e, p) {
    e.preventDefault()
    const k = newKey
    newKey = ''
    if (await act('ai/providers', { id: p.id, kind: p.kind, url: p.url_set ?? '', region: p.region ?? '', api_version: p.api_version ?? '', key: k })) rekey = ''
  }

  // ---- the models of each provider (asked once, on demand) ----
  let models = $state({})
  async function load(id, again = false) {
    if (!id || (models[id] && !again)) return
    models[id] = { loading: true, list: [] }
    try {
      const r = await get(`/api/team/${encodeURIComponent(team)}/ai/models?provider=${encodeURIComponent(id)}`)
      models[id] = { list: r.models ?? [], listed: r.listed }
    } catch (e) {
      models[id] = { list: [], error: e.code || 'cp' }
    }
  }
  /** What is known of `<provider>:<model>`: the team's checks, then the listing's hints. */
  function caps(p, m) {
    if (!p || !m) return null
    const checked = ai.models?.[`${p}:${m}`] ?? {}
    const listed = models[p]?.list?.find((x) => x.id === m) ?? {}
    const v = (k) => checked[k] ?? listed[k] ?? null
    return { tools: v('tools'), vision: v('vision'), audio: v('audio'), checked: Object.keys(checked).length > 0 }
  }

  // ---- the usages form (follows the server's values when they change) ----
  const split = (r) => {
    const i = (r ?? '').indexOf(':')
    return i > 0 ? { p: r.slice(0, i), m: r.slice(i + 1) } : { p: '', m: '' }
  }
  let form = $state({ chat: { p: '', m: '' }, images: { p: '', m: '' }, dictation: { p: '', m: '' }, fallback: { p: '', m: '' }, tasks: [] })
  const server = $derived(JSON.stringify(ai.usage ?? null))
  $effect(() => {
    const u = JSON.parse(server) ?? {}
    const f = { chat: split(u.chat), images: split(u.images), dictation: split(u.dictation), fallback: split(u.fallback), tasks: (u.tasks ?? []).map(split) }
    form = f
    // The models of the providers in use, without making this effect depend
    // on them (nor on the form it writes).
    const used = [f.chat, f.images, f.dictation, f.fallback, ...f.tasks].map((x) => x.p).filter(Boolean)
    untrack(() => used.forEach((p) => load(p)))
  })
  const ref = (x) => (x.p && x.m.trim() ? `${x.p}:${x.m.trim()}` : '')
  function choose(x, p) {
    x.p = p
    x.m = ''
    load(p)
  }
  async function saveUsage(e) {
    e.preventDefault()
    const body = { chat: ref(form.chat), images: ref(form.images), dictation: ref(form.dictation), fallback: ref(form.fallback), tasks: form.tasks.map(ref).filter(Boolean) }
    if (!body.chat) return
    const msg = ai.active
      ? "Enregistrer ces modèles ? Ils sont d'abord vérifiés, puis l'assistant redémarre avec eux (quelques secondes)."
      : "Utiliser les fournisseurs de l'équipe ? Les modèles sont d'abord vérifiés ; ensuite l'assistant ne passe plus par le crédit wagudesk : l'IA est facturée par vos fournisseurs."
    if (!confirm(msg)) return
    await act('ai/usage', body)
  }
  const warn = (need, c) => {
    if (!c || c[need] !== false) return ''
    if (need === 'tools') return "Ce modèle n'appelle pas d'outils : l'assistant ne peut pas travailler avec lui."
    if (need === 'vision') return 'Ce modèle ne lit pas les images.'
    return "Ce modèle ne prend pas l'audio."
  }
</script>

<section class="panel full" id="modeles-ia">
  <h2>Modèles IA {#if ai.active}<span class="pill pos">fournisseurs de l'équipe</span>{:else}<span class="pill grey">crédit wagudesk</span>{/if}</h2>
  <p class="hint">Vos propres comptes chez des fournisseurs d'IA : l'assistant les utilise à la place du crédit wagudesk, et l'IA vous est facturée directement par eux. Les clés sont vérifiées, gardées chiffrées sur le serveur et jamais réaffichées ; la liste des modèles et les tests passent par le serveur.</p>
  {#if ai.error}<p class="hint warn">La configuration de l'équipe est invalide ({ai.error}) : corrigez-la ci-dessous.</p>{/if}

  <h3 class="sub3">Fournisseurs</h3>
  {#if providers.length}
    <div class="tbl"><table>
      <thead><tr><th>Fournisseur</th><th class="hide-sm">Adresse</th><th>Test</th><th class="hide-sm">Usages</th><th></th></tr></thead>
      <tbody>
        {#each providers as p (p.id)}
          <tr>
            <td class="who"><code>{p.id}</code><span>{p.label}{#if !p.key_set && presetOf(p.kind).needs_key} · sans clé{/if}</span></td>
            <td class="hide-sm"><code>{p.host}</code></td>
            <td>
              {#if p.check?.ok}<span class="pill pos" title={when(p.check.at)}>ok</span>{#if p.check.models != null} <small class="faint">{p.check.models} modèles</small>{/if}
              {:else if p.check}<span class="pill grey" title={failure(p.check.error ?? '')}>échec</span>
              {:else}<span class="faint">—</span>{/if}
            </td>
            <td class="hide-sm">{#each p.used_by ?? [] as u (u)}<span class="tag">{USAGES.find((x) => x[0] === u)?.[1] ?? u}</span> {/each}</td>
            <td class="acts">
              {#if rekey === p.id}
                <form class="ghedit" onsubmit={(e) => saveKey(e, p)}>
                  <input type="password" name="key" aria-label="Nouvelle clé" required maxlength="4096" autocomplete="new-password" spellcheck="false" bind:value={newKey} />
                  <button class="link" type="submit" disabled={off}>Enregistrer</button>
                  <button class="link" type="button" onclick={() => { rekey = ''; newKey = '' }}>Annuler</button>
                </form>
              {:else}
                <button class="link" type="button" disabled={off} onclick={() => act('ai/test', { provider: p.id })}>Tester</button>
                <button class="link" type="button" disabled={off} onclick={() => { rekey = p.id; newKey = '' }}>Changer la clé</button>
                <button class="link danger" type="button" disabled={off || p.used_by?.length > 0} title={p.used_by?.length ? 'Utilisé par un usage : choisissez-en un autre là d\'abord' : undefined}
                  onclick={() => confirm(`Retirer le fournisseur ${p.id} ? Sa clé est effacée.`) && act('ai/providers/remove', { id: p.id })}>Retirer</button>
              {/if}
            </td>
          </tr>
          {#if p.check && !p.check.ok}<tr class="sub"><td colspan="5"><p class="hint warn">{failure(p.check.error ?? '')}</p></td></tr>{/if}
        {/each}
      </tbody>
    </table></div>
  {:else}
    <p class="empty">Aucun fournisseur pour l'instant.</p>
  {/if}

  {#if !adding}
    <div class="row add-row"><button class="btn sm" type="button" disabled={off} onclick={() => { adding = true; kind = '' }}>Ajouter un fournisseur</button></div>
  {:else if !kind}
    <div class="tiles" role="list">
      {#each presets as x (x.kind)}
        <button class="tile" class:compat={x.kind === 'openai-compatible'} type="button" role="listitem" onclick={() => pick(x.kind)}><b>{x.label}</b><span>{x.note}</span></button>
      {/each}
    </div>
    <div class="row"><button class="btn sm" type="button" onclick={() => (adding = false)}>Annuler</button></div>
  {:else}
    <form class="inline add" onsubmit={addProvider}>
      <p class="hint full-w"><b>{chosen.label}</b> · {chosen.note}{#if chosen.key_url}{' '}<a href={chosen.key_url} target="_blank" rel="noreferrer noopener">Créer une clé</a>{/if}</p>
      <label>Nom<input name="pid" required maxlength="32" pattern="[a-z0-9][a-z0-9\-]*" autocomplete="off" spellcheck="false" bind:value={pid} /></label>
      <label class="grow">Clé {#if !chosen.needs_key}<small>(facultative)</small>{/if}<input type="password" name="key" required={chosen.needs_key} maxlength="4096" autocomplete="new-password" spellcheck="false" bind:value={key} /></label>
      {#if chosen.needs_url || chosen.kind === 'openai-compatible'}
        <label class="grow">Adresse<input name="url" required type="text" inputmode="url" maxlength="300" placeholder={chosen.url_hint} autocomplete="off" spellcheck="false" bind:value={url} /></label>
      {/if}
      {#if chosen.needs_region}
        <label>Région<input name="region" required maxlength="30" placeholder="eu-central-1" autocomplete="off" spellcheck="false" bind:value={region} /></label>
      {/if}
      {#if chosen.api_version}
        <label>Version d'API <small>(facultative)</small><input name="api_version" maxlength="40" placeholder="2024-10-21" autocomplete="off" spellcheck="false" bind:value={apiVersion} /></label>
      {/if}
      <button class="btn sm primary" type="submit" disabled={off || !pid}>Vérifier et ajouter</button>
      <button class="btn sm" type="button" onclick={() => { kind = ''; key = '' }}>Retour</button>
    </form>
    <p class="hint">La clé est vérifiée (la liste des modèles est lue avec elle) avant d'être gardée. {#if chosen.kind === 'openai-compatible'}En <code>http://</code>, seulement vers une adresse privée (réseau local, VPN) ; sinon <code>https://</code>.{/if}</p>
  {/if}

  {#if providers.length}
    <h3 class="sub3">Usages</h3>
    <form class="usages" onsubmit={saveUsage}>
      <div class="tbl"><table>
        <thead><tr><th>Usage</th><th>Fournisseur</th><th>Modèle</th><th class="hide-sm">Capacités</th><th></th></tr></thead>
        <tbody>
          {#each USAGES as [u, label, what, need] (u)}
            {#each u === 'tasks' ? [...form.tasks, null] : [form[u]] as x, i (i)}
              {#if x}
                {@const c = caps(x.p, x.m.trim())}
                <tr>
                  <td class="who">{#if i === 0}{label}<span>{what}</span>{/if}</td>
                  <td><select aria-label="Fournisseur pour {label}" value={x.p} onchange={(e) => choose(x, e.currentTarget.value)}>
                    <option value="">{u === 'chat' ? 'choisir…' : 'aucun'}</option>
                    {#each providers as p (p.id)}<option value={p.id}>{p.id}</option>{/each}
                  </select></td>
                  <td>
                    {#if x.p}
                      <input class="model" aria-label="Modèle pour {label}" list="models-{x.p}" required={u === 'chat'} maxlength="200" autocomplete="off" spellcheck="false" placeholder={models[x.p]?.loading ? 'liste en cours…' : 'nom du modèle'} bind:value={x.m} />
                      {#if models[x.p]?.error}<small class="faint">{errorText(models[x.p].error)}</small>{/if}
                    {/if}
                  </td>
                  <td class="hide-sm caps">
                    {#if c}{#each CAPS as [k, l] (k)}<span class="cap" class:yes={c[k] === true} class:no={c[k] === false} title={c[k] == null ? 'inconnu' : c.checked ? 'vérifié' : 'annoncé par le fournisseur'}>{l}</span>{/each}{/if}
                  </td>
                  <td class="acts">
                    {#if x.p && x.m.trim()}<button class="link" type="button" disabled={off} onclick={() => act('ai/test', { provider: x.p, model: x.m.trim() })}>Tester</button>{/if}
                    {#if u === 'tasks'}<button class="link danger" type="button" onclick={() => form.tasks.splice(i, 1)}>Enlever</button>{/if}
                  </td>
                </tr>
                {#if warn(need, c)}<tr class="sub"><td></td><td colspan="4"><p class="hint warn">{warn(need, c)}</p></td></tr>{/if}
              {:else}
                <tr class:sub={i > 0}><td class="who">{#if i === 0}{label}<span>{what}</span>{/if}</td><td colspan="4"><button class="link more-link" type="button" onclick={() => form.tasks.push({ p: form.chat.p, m: '' })}>Ajouter un modèle pour les tâches</button></td></tr>
              {/if}
            {/each}
          {/each}
        </tbody>
      </table></div>
      {#each Object.entries(models) as [p, v] (p)}
        <datalist id="models-{p}">{#each v.list ?? [] as m (m.id)}<option value={m.id}></option>{/each}</datalist>
      {/each}
      {#if !ref(form.images)}<p class="hint warn">Sans modèle d'images, l'assistant ne lit pas les images jointes.</p>{/if}
      {#if !ref(form.dictation)}<p class="hint">Sans modèle de dictée, la dictée du chat est coupée.</p>{/if}
      <div class="row">
        <button class="btn sm primary" type="submit" disabled={off || !ref(form.chat)}>{ai.active ? 'Enregistrer' : "Utiliser les fournisseurs de l'équipe"}</button>
        {#if ai.active}
          <button class="btn sm" type="button" disabled={off} onclick={() => confirm("Revenir au crédit wagudesk ? L'assistant reprend les modèles de wagudesk et son crédit ; les fournisseurs de l'équipe restent enregistrés, inutilisés.") && act('ai/wagudesk', {})}>Revenir au crédit wagudesk</button>
        {/if}
      </div>
      <p class="hint">Chaque modèle est vérifié avant d'être enregistré : un appel d'outil pour la conversation, les tâches et le secours ; une image pour « Images » ; un court son pour « Dictée ». Puis l'assistant redémarre avec eux.</p>
    </form>
  {/if}
</section>
