<script>
  // The connection lost while the page is open (docs/BACKLOG.md 21): said
  // in a band, instead of errors on every action. The page itself, opened
  // without a connection, is static/app-sw.js's « Hors connexion ».
  import Icon from './Icon.svelte'

  let online = $state(typeof navigator === 'undefined' || navigator.onLine !== false)
</script>

<svelte:window ononline={() => (online = true)} onoffline={() => (online = false)} />
{#if !online}
  <div class="offline" role="status"><Icon name="alert" size={15} /> Hors connexion : WaguDesk attend le réseau pour envoyer et recevoir.</div>
{/if}

<style>
  .offline { display: flex; align-items: center; justify-content: center; gap: 8px; padding: 7px 14px; background: var(--wg-surface-2); color: var(--wg-text); border-bottom: 1px solid var(--wg-line-2); font-size: 13px; text-align: center; }
  .offline :global(svg) { flex: none; color: var(--wg-error); }
</style>
