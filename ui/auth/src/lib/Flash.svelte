<script>
  import Icon from '#lib/Icon.svelte'
  let { children } = $props()
</script>

<div class="flash" role="status"><Icon name="check" /><span>{@render children()}</span></div>
