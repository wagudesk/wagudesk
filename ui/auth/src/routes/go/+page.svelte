<script>
  // "Pas d'accès": wgd-auth serves this page at /go when the signed-in
  // account is not on the chat's team.
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { get } from '#auth/api.js'
  import Icon from '#lib/Icon.svelte'
  import Page from '#auth/Page.svelte'
  import Account from '#auth/Account.svelte'

  const rd = page.url.searchParams.get('rd') ?? ''
  let info = $state(null)
  onMount(async () => {
    try { info = await get(`/api/login?rd=${encodeURIComponent(rd)}`) } catch { info = {} }
  })
</script>

<Page title="Pas d'accès">
  <div class="state no"><Icon name="lock" size={24} /></div>
  <h1>Pas d'accès</h1>
  <p class="lede">Ce compte n'a pas accès à <span class="team">{info?.team ?? 'cet espace'}</span></p>
  {#if info?.me}<Account name={info.me.name} email={info.me.email} />{/if}
  <p class="lede">Demandez à un administrateur de l'équipe de vous ajouter avec cette adresse e-mail, ou utilisez un autre compte.</p>
  <a class="btn primary" href="/logout?rd={encodeURIComponent(rd)}&switch=1" data-sveltekit-reload>Utiliser un autre compte</a>
  {#snippet foot()}<p class="foot"><a href="/">Vos espaces</a></p>{/snippet}
</Page>
