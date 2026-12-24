<script>
  // The rest of the team's customer.toml, for the superadmins (wgd-cp's
  // /config, cp/src/team_config.rs): the assistant, the sign-in, the
  // connections (mail, accounting, DNS, browser, devices, repositories).
  // Each change is a commit by the superadmin, then the team deployed again
  // (or its sign-ins resynchronised): a task the page follows.
  import { get } from './api.js'
  import { errorText } from './messages.js'
  import TeamAssistant from './TeamAssistant.svelte'
  import TeamSignin from './TeamSignin.svelte'
  import TeamMail from './TeamMail.svelte'
  import TeamConnections from './TeamConnections.svelte'
  import TeamRepos from './TeamRepos.svelte'

  let { team, cp, act, busy = false } = $props()

  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)
  let cfg = $state(null), loadedFor = $state(''), loadErr = $state('')

  // Loaded for this team, and again when one of its changes has ended.
  const key = $derived(`${team.id}|${cp.task?.id ?? ''}|${cp.task?.state ?? ''}`)
  $effect(() => {
    const [id, , state] = key.split('|')
    if (state === 'running') return
    get(`/api/team/${encodeURIComponent(id)}/config`)
      .then((v) => { if (id === team.id) { cfg = v; loadedFor = id; loadErr = '' } })
      .catch((e) => { if (id === team.id) loadErr = e.code || 'cp' })
  })
</script>

{#if cfg && loadedFor === team.id}
  <!-- Keyed by the team: nothing typed (nor a password shown) follows to another team. -->
  {#key team.id}
    <TeamAssistant {cfg} {act} {off} />
    <TeamSignin {cfg} {act} {off} />
    <TeamMail {cfg} {act} {off} />
    <TeamConnections {cfg} {act} {off} />
    <TeamRepos {cfg} {act} {off} />
  {/key}
{:else if loadErr}
  <section class="panel full"><p class="hint warn">Configuration de l'équipe indisponible : {errorText(loadErr)}</p></section>
{/if}
