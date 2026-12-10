<script>
  // The team page: for the team's admins and wagudesk's superadmins.
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { get, post, signin } from '#auth/api.js'
  import { errorText } from '#auth/messages.js'
  import Page from '#auth/Page.svelte'
  import Alert from '#auth/Alert.svelte'
  import Loading from '#auth/Loading.svelte'
  import Refused from '#auth/Refused.svelte'
  import OkFlash from '#auth/OkFlash.svelte'
  import Task from '#auth/Task.svelte'
  import TeamView from '#auth/TeamView.svelte'

  const id = page.params.id
  let data = $state(null), refused = $state(''), busy = $state(false)
  // Back from GitHub (/github/callback): what happened there.
  const gh = page.url.searchParams.get('github') ?? ''
  const ghOk = ['connecting', 'updated', 'requested'].includes(gh)
  let ok = $state(page.url.searchParams.get('ok') === 'back' ? 'back' : ghOk ? `gh-${gh}` : ''), err = $state(gh && !ghOk ? gh : ''), asked = $state(null)

  async function load() {
    try { data = await get(`/api/team/${encodeURIComponent(id)}`) } catch (e) {
      if (e.status === 401) return signin()
      if (!data) refused = e.code
    }
  }
  onMount(load)
  // A Stripe payment confirms within seconds: look again a few times.
  onMount(() => {
    if (ok !== 'back') return
    let n = 0
    const i = setInterval(() => { load(); if (++n >= 5) clearInterval(i) }, 4000)
    return () => clearInterval(i)
  })
  $effect(() => {
    if (data?.cp?.task?.state !== 'running') return
    const t = setTimeout(load, 2000)
    return () => clearTimeout(t)
  })

  async function act(action, body) {
    busy = true; ok = ''; err = ''
    try {
      const r = await post(`/api/team/${encodeURIComponent(id)}/${action}`, body, data.token)
      if (r.url) { location.assign(r.url); return true }
      if (r.task) asked = r.task
      else ok = action
      await load()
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
  <Page title={data?.name ?? 'Équipe'} wide solo>
    <div class="main">
      {#if !data}
        <Loading />
      {:else}
        <Task task={data.cp?.task} {asked} />
        {#if data.cp_on && !data.cp}<Alert>La gestion des membres est momentanément indisponible.</Alert>{/if}
        <OkFlash {ok} />
        {#if err}<Alert>{errorText(err, data.cp?.domains, Math.round(data.llm?.max ?? 50))}</Alert>{/if}
        {#if data.llm?.error}<Alert>Le crédit IA est momentanément indisponible.</Alert>{/if}
        <TeamView team={data} mode="team" {act} {busy} />
      {/if}
    </div>
    {#snippet foot()}
      {#if data}<p class="foot"><a href="/">Vos espaces</a> · Connecté·e : {data.email} · <a href="/logout" data-sveltekit-reload>Se déconnecter</a></p>{/if}
    {/snippet}
  </Page>
{/if}
