<script>
  // The "working" indicator: see panicdot.js. The trail is drawn from 30 px up.
  import { onMount } from 'svelte'
  import { mount } from './panicdot.js'

  let { size = 26, label = 'Travail en cours' } = $props()
  let svg
  onMount(() => mount(svg, { trail: size >= 30 }))
</script>

<svg bind:this={svg} class="pd" viewBox="-50 -50 100 100" width={size} height={size} role="img" aria-label={label}></svg>

<style>
  .pd { display: block; flex: none; overflow: visible; }
  .pd :global(.flash) { fill: none; stroke: var(--wg-warn); stroke-linecap: round; stroke-width: 1.6; opacity: 0; }
  .pd :global(.trail circle), .pd :global(.calm), .pd :global(.halo) { fill: var(--wg-accent-3); }
  .pd :global(.hot) { fill: var(--wg-warn); }
  .pd :global(.ink) { fill: none; stroke: var(--wg-accent-3); stroke-width: .8; }
</style>
