<script>
  // A team's « Sauvegardes », for the superadmins (wgd-cp; cp/src/backup.rs):
  // the list (encrypted archives on S3), one now, and a restore: the team's
  // id typed again; the team's containers stop while it is put back, and its
  // current files are kept aside on the server.
  import { get } from './api.js'
  import { opsError } from './opsMessages.js'

  let { team, cp, act, busy = false } = $props()

  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)

  let list = $state(null), failed = $state(''), picked = $state(''), typed = $state('')
  async function load() {
    try {
      list = (await get(`/api/ops/${encodeURIComponent(team.id)}/backups`)).backups ?? []
      failed = ''
    } catch (e) {
      failed = e.code
    }
  }
  // Again when the team changes or one of its tasks ends (a backup made).
  const key = $derived(`${team.id}:${cp.task?.id ?? ''}:${cp.task?.state ?? ''}`)
  $effect(() => {
    if (key.endsWith(':running')) return
    picked = ''
    typed = ''
    load()
  })

  async function restore(e) {
    e.preventDefault()
    if (typed.trim() !== team.id) return
    if (await act('ops/restore', { backup: picked, confirm: typed.trim() })) { picked = ''; typed = '' }
  }
</script>

<section class="panel full" id="sauvegardes">
  <h2>Sauvegardes {#if list}<span class="n">{list.length}</span>{/if}</h2>
  {#if failed}
    <p class="hint warn">{opsError(failed) ?? 'Liste indisponible.'}</p>
  {:else if !list}
    <p class="empty">Lecture de la liste…</p>
  {:else if !list.length}
    <p class="empty">Aucune sauvegarde de cette équipe pour l'instant.</p>
  {:else}
    <div class="tbl"><table>
      <thead><tr><th>Date</th><th class="hide-sm">Taille</th><th></th></tr></thead>
      <tbody>
        {#each list.slice(0, 20) as b (b.name)}
          <tr>
            <td class="when">{b.when}</td>
            <td class="hide-sm">{b.size}</td>
            <td class="acts"><button class="link danger" type="button" disabled={off} onclick={() => { picked = b.name; typed = '' }}>Restaurer</button></td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  {/if}
  {#if picked}
    <form class="inline restore" onsubmit={restore}>
      <p class="hint warn">Restaurer <b>{list?.find((b) => b.name === picked)?.when ?? picked}</b> remplace les conversations, fichiers et images de l'équipe par ceux de cette sauvegarde. Les conteneurs de l'équipe s'arrêtent pendant l'opération ; ses données actuelles sont gardées à part sur le serveur.</p>
      <label class="grow">Pour confirmer, tapez l'identifiant de l'équipe : <code>{team.id}</code><input name="confirm" autocomplete="off" spellcheck="false" bind:value={typed} /></label>
      <button class="btn sm danger" type="submit" disabled={off || typed.trim() !== team.id}>Restaurer</button>
      <button class="btn sm" type="button" onclick={() => { picked = ''; typed = '' }}>Annuler</button>
    </form>
  {/if}
  <div class="row now">
    <button class="btn sm" type="button" disabled={off} onclick={() => act('ops/backup', {})}>Sauvegarder maintenant</button>
  </div>
  <p class="hint">Une sauvegarde par jour, chiffrée pour la clé de l'équipe, gardée selon la rétention de wagudesk. « Sauvegarder maintenant » en ajoute une tout de suite (une opération à la fois).</p>
</section>

<style>
  form.restore { margin: 12px 0 0; }
  form.restore .hint { flex: 1 1 100%; margin: 0; }
  form.restore input { width: 100%; }
  .now { margin: 12px 0; }
</style>
