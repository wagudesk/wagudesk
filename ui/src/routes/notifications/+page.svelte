<script>
  // Moved into « Activité » (its Notifications tab).
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { base } from '#lib/base.js'
  onMount(() => goto(`${base}/activite?vue=notifications`, { replaceState: true }))
</script>
