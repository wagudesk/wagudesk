<script>
  // The superadmin page: every team on the left (credit at a glance,
  // totals), the selected one (?team=) on the right.
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { get, post, signin } from '#auth/api.js'
  import { errorText } from '#auth/messages.js'
  import { usd, chf, initial, level } from '#auth/fmt.js'
  import Page from '#auth/Page.svelte'
  import Alert from '#auth/Alert.svelte'
  import Loading from '#auth/Loading.svelte'
  import Refused from '#auth/Refused.svelte'
  import OkFlash from '#auth/OkFlash.svelte'
  import Task from '#auth/Task.svelte'
  import TeamView from '#auth/TeamView.svelte'

  const wanted = $derived(page.url.searchParams.get('team') ?? '')
  let data = $state(null), refused = $state(''), busy = $state(false)
  let ok = $state(''), err = $state(''), asked = $state(null)

  async function load(team = wanted) {
    try { data = await get(`/api/admin?team=${encodeURIComponent(team)}`) } catch (e) {
      if (e.status === 401) return signin()
      if (!data) refused = e.code
    }
  }
  // Another team picked: its data (and no message of the previous one).
  $effect(() => {
    const w = wanted
    ok = ''; err = ''; asked = null
    load(w)
  })
  $effect(() => {
    if (data?.team?.cp?.task?.state !== 'running') return
    const t = setTimeout(() => load(data.team.id), 2000)
    return () => clearTimeout(t)
  })

  const total = $derived.by(() => {
    const s = { used: 0, left: 0, chf: 0, members: 0 }
    for (const t of data?.teams ?? []) { s.used += t.used_month ?? 0; s.left += t.remaining ?? 0; s.chf += t.paid_chf_total ?? 0; s.members += t.members }
    return s
  })

  async function act(action, body) {
    const id = data.team.id
    busy = true; ok = ''; err = ''
    try {
      const own = action === 'credit' || action === 'model'
      const r = own
        ? await post(`/api/admin/${action}`, { ...body, team: id }, data.token)
        : await post(`/api/team/${encodeURIComponent(id)}/${action}`, body, data.team.token)
      if (r.task) asked = r.task
      else ok = action
      await load(id)
      return true
    } catch (e) {
      if (e.status === 401) signin()
      err = e.code
      return false
    } finally {
      busy = false
    }
  }
</script>

{#if refused}
  <Refused code={refused} />
{:else}
  <Page title="Administration" wide>
    {#if !data}
      <div class="main"><Loading /></div>
    {:else}
      <div class="adm">
        <nav class="side" aria-label="Équipes">
          <h2>Équipes <span>{data.teams.length}</span></h2>
          {#each data.teams as t (t.id)}
            {@const on = data.team?.id === t.id}
            <a class="si" class:on href="/admin?team={encodeURIComponent(t.id)}" aria-current={on ? 'page' : undefined} onclick={(e) => { e.preventDefault(); goto(`/admin?team=${encodeURIComponent(t.id)}`, { keepFocus: true, noScroll: true }) }}>
              <span class="ini" aria-hidden="true">{initial(t.name)}</span>
              <span class="txt"><b>{t.name}</b><span><i class="dot {t.byok ? 'ok' : level(t)}" aria-hidden="true"></i>{t.byok ? "clé de l'équipe" : t.remaining != null ? `${usd(t.remaining)} restants` : 'crédit inconnu'}</span></span>
            </a>
          {/each}
          <div class="tot">
            <h2>Total</h2>
            <div>Utilisé ce mois<b>{usd(total.used)}</b></div>
            <div>Crédit restant<b>{usd(total.left)}</b></div>
            <div>Ventes Stripe<b>{chf(total.chf)}</b></div>
            <div>Membres<b>{total.members}</b></div>
          </div>
        </nav>
        <div class="main">
          {#if data.team}<Task task={data.team.cp?.task} {asked} />{/if}
          <OkFlash {ok} />
          {#if err}<Alert>{err === 'llm' ? "L'action n'a pas abouti (wgd-llm) : rien n'a changé, ou le changement suivra dans les 15 minutes. Voir les logs de wgd-llm." : errorText(err, data.team?.cp?.domains, Math.round(data.max))}</Alert>{/if}
          {#if data.llm_error}<Alert>Crédit IA indisponible : {data.llm_error}.</Alert>{/if}
          {#if !data.team}
            <h1>Administration</h1><p class="lede end">Aucune équipe déployée.</p>
          {:else}
            {#if data.team.cp_on && !data.team.cp}<Alert>La gestion des membres est momentanément indisponible.</Alert>{/if}
            <TeamView team={data.team} mode="super" {act} {busy} />
          {/if}
        </div>
      </div>
    {/if}
    {#snippet foot()}
      {#if data}<p class="foot"><a href="/">Vos espaces</a> · Connecté·e : {data.email} · <a href="/logout" data-sveltekit-reload>Se déconnecter</a></p>{/if}
    {/snippet}
  </Page>
{/if}
