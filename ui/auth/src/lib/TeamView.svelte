<script>
  // One team, as its admins (mode "team": /team/<id>) or wagudesk's
  // superadmins (mode "super": /admin) see it: links, AI credit, model,
  // payments, members (editable through wgd-cp: Manage) and history.
  // act(action, body) runs an action (the page knows where); it resolves
  // to true when it went through.
  import Icon from '#lib/Icon.svelte'
  import Alert from './Alert.svelte'
  import Manage from './Manage.svelte'
  import Settings from './Settings.svelte'
  import TeamOps from './TeamOps.svelte'
  import TeamBackups from './TeamBackups.svelte'
  import TeamDanger from './TeamDanger.svelte'
  import TeamConfig from './TeamConfig.svelte'
  import { usd, chf, when, month, initial, level } from './fmt.js'

  let { team, mode, act, busy = false } = $props()

  const QUICK = [5, 10, 25]
  const t = $derived(team.llm?.team ?? null)
  const models = $derived(team.llm?.models ?? [])
  const max = $derived(Math.round(team.llm?.max ?? 50))
  const cur = $derived(models.find((m) => m.name === t?.model?.name))
  const ratio = $derived(t?.limit > 0 ? Math.min(1, Math.max(0, (t.remaining ?? 0) / t.limit)) : 0)
  const admins = $derived(team.members.filter((m) => m.role === 'admin').length)
  const withPw = $derived(team.members.filter((m) => m.password).length)

  let other = $state('')
  let model = $state('')
  $effect(() => { model = t?.model?.name ?? '' })

  async function giveOther(e) {
    e.preventDefault()
    if (await act('credit', { usd: other })) other = ''
  }
</script>

<header class="head">
  <span class="ini" aria-hidden="true">{initial(team.name)}</span>
  <div><h1>{team.name}</h1><div class="sub"><code>{team.id}</code><span>·</span><span>{team.host}</span></div></div>
  <div class="chips">
    <a class="chip" href={team.chat}>Chat <Icon name="external" size={13} /></a>
    {#if team.site}<a class="chip" href={team.site}>Site <Icon name="external" size={13} /></a>{/if}
    {#if mode === 'super'}<a class="chip" href="/team/{team.id}">Page d'équipe</a>{/if}
  </div>
</header>

{#if t?.limit != null}
  <div class="stats">
    <div><span>Crédit restant</span><b class="lv-{level(t)}">{usd(t.remaining)}</b><i class="gauge"><i style="width:{Math.round(ratio * 100)}%"></i></i><small>sur {usd(t.limit)} ce mois</small></div>
    <div><span>Utilisé en {month(t.month)}</span><b>{usd(t.used_month)}</b><small>forfait mensuel {usd(t.monthly_usd)}</small></div>
    <div><span>Crédit en plus</span><b>{usd(t.extra_left)}</b><small>gardé jusqu'à épuisement</small></div>
    <div><span>Dépensé au total</span><b>{usd(t.used_total)}</b><small>depuis la création de l'équipe</small></div>
  </div>
{:else if t?.byok && team.cp?.ai?.active}
  <div class="stats one"><div><span>Modèles IA</span><b>Fournisseurs de l'équipe</b><small>conversation : {team.cp.ai.usage?.chat} · l'IA est facturée directement par les fournisseurs de l'équipe, sans crédit wagudesk</small></div></div>
{:else if t?.byok && team.cp?.endpoint}
  <div class="stats one"><div><span>Modèle IA</span><b>{team.cp.endpoint.host}</b><small>le point d'accès de l'équipe ({team.cp.endpoint.model}) : les requêtes partent là et nulle part ailleurs, sans crédit wagudesk</small></div></div>
{:else if t?.byok}
  <div class="stats one"><div><span>Crédit IA</span><b>Clé de l'équipe</b><small>l'IA est payée sur le compte OpenRouter de l'équipe</small></div></div>
{:else if t}
  <Alert>Crédit IA indisponible pour cette équipe (OpenRouter injoignable).</Alert>
{/if}

<div class="panels">
  {#if t?.limit != null}
    {#if mode === 'super'}
      <section class="panel">
        <h2>Offrir du crédit</h2>
        <p class="hint">Gratuit pour l'équipe : ajouté au crédit en plus, gardé jusqu'à épuisement (de 1 à {max} $).</p>
        <div class="row quick">
          {#each QUICK as n (n)}<button class="btn sm" type="button" disabled={busy} onclick={() => act('credit', { usd: n })}>+{n} $</button>{/each}
        </div>
        <form class="inline" onsubmit={giveOther}>
          <label>Autre montant ($)<input type="number" name="usd" min="1" max={max} step="1" placeholder="15" required bind:value={other} /></label>
          <button class="btn sm primary" type="submit" disabled={busy}>Offrir</button>
        </form>
      </section>
    {:else}
      <section class="panel">
        <h2>Acheter du crédit</h2>
        <p class="hint">Paiement par carte (Stripe). Le crédit s'ajoute au crédit en plus dès que le paiement est confirmé, et reste jusqu'à épuisement.</p>
        {#if !t.packs?.length}
          <p class="empty">Aucun pack en vente pour l'instant.</p>
        {:else}
          <div class="packs">
            {#each t.packs as k (k.name)}
              <button class="pack" type="button" disabled={busy} onclick={() => act('buy', { pack: k.name })}><b>{usd(k.credit_usd)}</b><span>{chf(k.price_chf)}</span></button>
            {/each}
          </div>
        {/if}
      </section>
    {/if}

    <section class="panel">
      <h2>Modèle</h2>
      <p class="mname">{t.model?.label ?? '?'}</p>
      <p class="mnote">{cur?.note ?? ''}</p>
      <div class="tags">
        {#if cur?.model}<span class="tag">{cur.model}</span>{/if}
        {#each cur?.providers ?? [] as p (p)}<span class="tag">via {p}</span>{/each}
        {#if cur?.reasoning}<span class="tag">raisonnement</span>{/if}
      </div>
      <form class="inline" onsubmit={(e) => { e.preventDefault(); act('model', { name: model }) }}>
        <label class="grow">Changer pour<select name="name" bind:value={model}>{#each models as m (m.name)}<option value={m.name}>{m.label ?? m.name}</option>{/each}</select></label>
        <button class="btn sm" type="submit" disabled={busy || model === t.model?.name}>Changer</button>
      </form>
    </section>

    <section class="panel full">
      {#if mode === 'super'}
        <h2>Paiements <span class="n">{t.stripe_account ? 'client Stripe créé' : 'pas encore de client Stripe'}</span></h2>
        <div class="kv"><div><span>Ventes</span><b>{chf(t.paid_chf_total)}</b></div><div><span>Crédit acheté</span><b>{usd(t.bought_usd_total)}</b></div><div><span>Crédit offert</span><b>{usd(t.given_usd_total)}</b></div></div>
      {:else}
        <h2>Achats</h2>
        <div class="kv"><div><span>Payé</span><b>{chf(t.paid_chf_total)}</b></div><div><span>Crédit acheté</span><b>{usd(t.bought_usd_total)}</b></div><div><span>Offert par wagudesk</span><b>{usd(t.given_usd_total)}</b></div></div>
      {/if}
      {#if !t.pending?.length}
        <p class="empty">{t.paid_count ?? 0} achat(s) réglé(s), aucun paiement en attente.</p>
      {:else}
        <div class="tbl"><table>
          <thead><tr><th>En attente depuis</th><th>Pack</th><th>Par</th></tr></thead>
          <tbody>{#each t.pending as p, i (i)}<tr><td class="when">{when(p.created)}</td><td>{p.pack ?? '?'}</td><td>{p.by ?? '?'}</td></tr>{/each}</tbody>
        </table></div>
      {/if}
    </section>
  {/if}

  {#if team.cp}
    <!-- The superadmin's settings first: below, the history may be long. -->
    {#if mode === 'super'}<Settings {team} cp={team.cp} {act} {busy} /><TeamConfig {team} cp={team.cp} {act} {busy} />{/if}
    {#if mode === 'super'}<TeamOps {team} cp={team.cp} {act} {busy} />{/if}
    {#if mode === 'super'}<TeamBackups {team} cp={team.cp} {act} {busy} />{/if}
    <Manage cp={team.cp} {act} {busy} install={team.github_install} team={team.id} />
  {:else}
    <section class="panel full">
      <h2>Membres <span class="n">{team.members.length} · {admins} admin{admins > 1 ? 's' : ''} · {withPw} avec mot de passe</span></h2>
      <div class="tbl"><table>
        <thead><tr><th>Membre</th><th>Login</th><th>Rôle</th><th class="hide-sm">Mot de passe</th></tr></thead>
        <tbody>
          {#each team.members as m (m.email)}
            <tr>
              <td class="who">{#if m.name}{m.name}<span>{m.email}</span>{:else}{m.email}{/if}</td>
              <td><code>{m.login}</code></td>
              <td>{#if m.role === 'admin'}<span class="pill">admin</span>{:else}membre{/if}</td>
              <td class="hide-sm">{m.password ? 'oui' : '—'}</td>
            </tr>
          {/each}
        </tbody>
      </table></div>
    </section>
  {/if}

  <section class="panel full">
    <h2>Historique</h2>
    {#if !t?.history?.length}
      <p class="empty">Rien pour l'instant : les achats, le crédit offert et les changements de modèle s'afficheront ici.</p>
    {:else}
      <div class="tbl"><table>
        <thead><tr><th>Date</th><th>Événement</th><th class="hide-sm">Par</th></tr></thead>
        <tbody>
          {#each t.history as h, i (i)}
            <tr>
              <td class="when">{when(h.at)}</td>
              <td>
                {#if h.model}<span class="pill grey">modèle</span> → <b>{h.model}</b>
                {:else if h.credit_usd != null && h.paid_chf != null}<span class="pill pos">achat</span> <b>+{usd(h.credit_usd)}</b> · pack {h.pack ?? '?'}, {chf(h.paid_chf)}
                {:else if h.credit_usd != null}<span class="pill">offert</span> <b>+{usd(h.credit_usd)}</b>
                {:else}?{/if}
              </td>
              <td class="hide-sm">{h.by ?? '?'}</td>
            </tr>
          {/each}
        </tbody>
      </table></div>
    {/if}
  </section>
  {#if mode === 'super' && team.cp}<TeamDanger {team} cp={team.cp} {act} {busy} />{/if}
</div>
