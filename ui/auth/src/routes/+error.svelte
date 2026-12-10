<script>
  import { page } from '$app/state'
  import Icon from '#lib/Icon.svelte'
  import Page from '#auth/Page.svelte'
</script>

<Page title="Introuvable">
  <div class="state no"><Icon name="alert" size={24} /></div>
  <h1>{page.status === 404 ? 'Introuvable' : 'Erreur'}</h1>
  <p class="lede end">{page.status === 404 ? "Cette page n'existe pas." : page.error?.message}</p>
  {#snippet foot()}<p class="foot"><a href="/">Vos espaces</a></p>{/snippet}
</Page>
