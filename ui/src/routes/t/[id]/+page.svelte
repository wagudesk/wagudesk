<script>
  import { page } from '$app/state'
  import Chat from '#lib/Chat.svelte'
</script>

{#key page.params.id}
  <Chat id={page.params.id} />
{/key}
