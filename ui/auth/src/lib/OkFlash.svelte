<script>
  import Flash from './Flash.svelte'
  let { ok } = $props()
</script>

{#if ok === 'model'}
  <Flash>Modèle changé : il s'applique dès le prochain message.</Flash>
{:else if ok === 'credit'}
  <Flash>Crédit offert.</Flash>
{:else if ok === 'gh-connecting'}
  <Flash>GitHub est connecté : la connexion s'enregistre. Ajoutez ensuite les dépôts où l'assistant doit travailler.</Flash>
{:else if ok === 'gh-updated'}
  <Flash>Réglages GitHub enregistrés : les dépôts visibles sont à jour.</Flash>
{:else if ok === 'gh-requested'}
  <Flash>Demande envoyée aux propriétaires de l'organisation sur GitHub : une fois l'application acceptée, revenez la connecter ici.</Flash>
{:else if ok === 'back'}
  <Flash>Retour de Stripe. Si le paiement est passé, le crédit s'ajoute ici dans quelques secondes.</Flash>
{/if}
