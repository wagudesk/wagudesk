<script>
  // A page this account may not see (team page, superadmin page).
  import Icon from '#lib/Icon.svelte'
  import Page from './Page.svelte'
  let { code } = $props()
  const T = {
    unknown: ['Équipe inconnue', "Cette équipe n'existe pas."],
    member: ['Réservé aux administrateurs', "Cette page est réservée aux administrateurs de l'équipe : demandez-leur d'acheter du crédit ou de changer de modèle."],
    outsider: ['Accès refusé', "Ce compte ne fait pas partie de cette équipe."],
    superadmin: ['Accès refusé', 'Cette page est réservée aux superadmins de wagudesk.'],
  }
  const [title, msg] = $derived(T[code] ?? ['Indisponible', 'La page ne peut pas s\'afficher pour l\'instant : réessayez dans un instant.'])
</script>

<Page {title}>
  <div class="state no"><Icon name="lock" size={24} /></div>
  <h1>{title}</h1>
  <p class="lede end">{msg}</p>
  {#snippet foot()}<p class="foot"><a href="/">Retour</a></p>{/snippet}
</Page>
