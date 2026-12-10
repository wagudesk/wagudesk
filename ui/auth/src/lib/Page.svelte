<script>
  // A page of the sign-in: the brand, a card, an optional foot.
  // wide: the team and superadmin pages; solo: one team (narrower).
  let { title, wide = false, solo = false, children, foot } = $props()
</script>

<svelte:head><title>{title} - WaguDesk</title></svelte:head>

<div class="shell" class:wide class:solo>
  <a class="brand" href="/" aria-label="WaguDesk"><img src="/brand/logo.svg" alt="" /><span>WaguDesk</span></a>
  <main class="card">{@render children()}</main>
  {#if foot}{@render foot()}{/if}
</div>
