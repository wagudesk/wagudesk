<script>
  import Icon from '#lib/Icon.svelte'
  let { children } = $props()
</script>

<div class="alert" role="alert"><Icon name="info" /><span>{@render children()}</span></div>
