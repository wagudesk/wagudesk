<script>
  import Flash from './Flash.svelte'
  let { ok } = $props()
</script>

{#if ok === 'model'}
  <Flash>Modèle changé : il s'applique dès le prochain message.</Flash>
{:else if ok === 'credit'}
  <Flash>Crédit offert.</Flash>
{:else if ok === 'back'}
  <Flash>Retour de Stripe. Si le paiement est passé, le crédit s'ajoute ici dans quelques secondes.</Flash>
{/if}
