<script>
  // Signed out (wgd-auth cleared the cookie before serving this page).
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { get } from '#auth/api.js'
  import Icon from '#lib/Icon.svelte'
  import Page from '#auth/Page.svelte'

  let info = $state(null)
  onMount(async () => {
    try { info = await get(`/api/login?rd=${encodeURIComponent(page.url.searchParams.get('rd') ?? '')}`) } catch { info = { rd: '' } }
  })
  const again = $derived(info?.rd ? `/login?rd=${encodeURIComponent(info.rd)}` : '/login')
</script>

<Page title="Déconnecté·e">
  <div class="state ok"><Icon name="check" size={24} /></div>
  <h1>Vous êtes déconnecté·e</h1>
  <p class="lede">À bientôt{#if info?.team} sur l'espace de {info.team}{/if} !</p>
  <a class="btn primary" href={again}>Se reconnecter</a>
</Page>
