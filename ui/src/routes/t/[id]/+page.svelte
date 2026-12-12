<script>
  import { page } from '$app/state'
  import Chat from '#lib/Chat.svelte'
</script>

<!-- ?m=<message id>: opened from the search, that message in view. -->
{#key page.params.id}
  <Chat id={page.params.id} focus={page.url.searchParams.get('m')} />
{/key}
