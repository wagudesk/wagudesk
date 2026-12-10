<script>
  // The sign-in: one button per provider and, for a team with passwords,
  // its logins. `error` in the address: "1" (a provider), "down" (`p` did
  // not answer).
  import { onMount } from 'svelte'
  import { page } from '$app/state'
  import { get, post } from '#auth/api.js'
  import Icon from '#lib/Icon.svelte'
  import Page from '#auth/Page.svelte'
  import Alert from '#auth/Alert.svelte'
  import Loading from '#auth/Loading.svelte'
  import ProviderMark from '#auth/ProviderMark.svelte'

  const q = page.url.searchParams
  let info = $state(null)
  let error = $state(q.get('error') ?? '')
  let login = $state(''), password = $state(''), busy = $state(false), open = $state(false)

  async function load() {
    try { info = await get(`/api/login?rd=${encodeURIComponent(q.get('rd') ?? '')}`) } catch { error = error || '1'; info = { providers: [], rd: '' } }
  }
  onMount(load)

  const down = $derived(info?.providers.find((p) => p.id === q.get('p'))?.name ?? 'Ce service')

  async function submit(e) {
    e.preventDefault()
    busy = true
    try {
      const r = await post('/api/password', { rd: info.rd, t: info.password, login, password })
      location.assign(r.to)
      return
    } catch (x) {
      error = x.code === 'throttled' ? 'throttled' : x.code === 'password' ? 'password' : '1'
      password = ''
      if (x.code === 'form') await load()
    }
    busy = false
  }
</script>

<Page title="Connexion">
  <h1>Connexion</h1>
  {#if info?.team}
    <p class="lede">Accédez à l'espace de <span class="team">{info.team}</span></p>
  {:else}
    <p class="lede">Accédez à l'espace de votre équipe.</p>
  {/if}
  {#if error === 'password'}
    <Alert>Identifiant ou mot de passe incorrect.</Alert>
  {:else if error === 'throttled'}
    <Alert>Trop d'essais pour cet identifiant. Réessayez dans quelques minutes.</Alert>
  {:else if error === 'down'}
    <Alert>La connexion avec {down} est momentanément indisponible. Réessayez dans un instant, ou choisissez un autre moyen.</Alert>
  {:else if error}
    <Alert>La connexion n'a pas abouti. Réessayez ; si le problème continue, prévenez l'administrateur de votre équipe.</Alert>
  {/if}
  {#if !info}
    <Loading />
  {:else}
    <div class="stack">
      {#each info.providers as p, i (p.id)}
        <a class="btn" class:primary={i === 0} href="/start/{encodeURIComponent(p.id)}?rd={encodeURIComponent(info.rd)}" data-sveltekit-reload><ProviderMark id={p.id} /><span>Continuer avec {p.name}</span></a>
      {/each}
    </div>
    {#if info.password}
      <div class="divider">ou</div>
      <details open={open || error === 'password' || error === 'throttled'} ontoggle={(e) => (open = e.currentTarget.open)}>
        <summary>Identifiant et mot de passe <Icon name="chevron" size={16} /></summary>
        <form onsubmit={submit}>
          <label>Identifiant<input name="login" autocomplete="username" autocapitalize="none" spellcheck="false" required bind:value={login} /></label>
          <label>Mot de passe<input name="password" type="password" autocomplete="current-password" required bind:value={password} /></label>
          <button class="btn ink" type="submit" disabled={busy}>Se connecter</button>
        </form>
      </details>
    {/if}
  {/if}
  {#snippet foot()}<p class="note">Seuls votre nom et votre e-mail sont utilisés.</p>{/snippet}
</Page>
