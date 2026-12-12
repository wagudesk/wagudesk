<script>
  // Moved into « Activité » (its Tâches tab).
  import { onMount } from 'svelte'
  import { goto } from '$app/navigation'
  import { base } from '#lib/base.js'
  onMount(() => goto(`${base}/activite?vue=taches`, { replaceState: true }))
</script>
