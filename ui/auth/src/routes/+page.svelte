<script>
  // "Vos espaces": the account's teams, the teams it manages, and every
  // team for a superadmin.
  import { onMount } from 'svelte'
  import { get, signin } from '#auth/api.js'
  import { errorText } from '#auth/messages.js'
  import Page from '#auth/Page.svelte'
  import Account from '#auth/Account.svelte'
  import Alert from '#auth/Alert.svelte'
  import Loading from '#auth/Loading.svelte'
  import TeamLink from '#auth/TeamLink.svelte'

  let me = $state(null), error = $state('')
  onMount(async () => {
    try { me = await get('/api/me') } catch (e) { if (e.status === 401) signin(); else error = e.code }
  })
</script>

<Page title="Vos espaces">
  {#if error}
    <h1>Vos espaces</h1><Alert>{errorText(error)}</Alert>
  {:else if !me}
    <Loading />
  {:else}
    <h1>Bonjour {me.first}</h1>
    {#if !me.teams.length}
      <p class="lede">Ce compte n'est encore dans aucune équipe.</p>
      <Account name={me.name} email={me.email} />
      <p class="lede end">Demandez à l'administrateur de votre équipe de vous ajouter avec cette adresse e-mail.</p>
    {:else}
      <p class="lede">Où voulez-vous retrouver {me.brand} ?</p>
      <div class="teams">
        {#each me.teams as t (t.id)}<TeamLink href={t.url} name={t.name} sub={t.host} />{/each}
      </div>
      {#if me.managed.length}
        <div class="section">Administration de l'équipe</div>
        <div class="teams">
          {#each me.managed as t (t.id)}<TeamLink href="/team/{t.id}" name="Gérer {t.name}" sub="crédit IA, modèle, achats, membres" icon="users" kind="sa" />{/each}
        </div>
      {/if}
    {/if}
    {#if me.superadmin}
      <div class="section">Toutes les équipes <span class="badge">Superadmin</span></div>
      <div class="teams">
        <TeamLink href="/admin" name="Administration" sub="{me.count} équipe{me.count > 1 ? 's' : ''} · crédit IA, modèles, membres" icon="crown" kind="sa" />
        {#if !me.others.length}<p class="lede end">Aucune autre équipe.</p>{/if}
        {#each me.others as t (t.id)}<TeamLink href={t.url} name={t.name} sub="Pas de compte dans cette équipe" kind="dim" />{/each}
      </div>
    {/if}
  {/if}
  {#snippet foot()}
    {#if me}<p class="foot">Connecté·e : {me.email} · <a href="/logout" data-sveltekit-reload>Se déconnecter</a></p>{/if}
  {/snippet}
</Page>
