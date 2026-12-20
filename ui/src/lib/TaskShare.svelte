<script>
  // « Partage » of a scheduled task's page (docs/BACKLOG.md 09, second lot;
  // agent/src/schedule.rs share_task): the member it runs as shares its
  // page and its runs (every one that ran as her, past and to come) to
  // read them or take part; for a team task an admin may too, on her
  // behalf (`on_behalf`: the runs as the owner, never the admin's own),
  // and the owner sees and may take back what an admin shared; an
  // invitee sees who shared it, whose runs, and may leave. When a team
  // task changed owner, the invitations still opening a former owner's
  // runs are listed by that owner (« ancien propriétaire »): an admin sees
  // and removes all of them, the former owner hers (`past`).
  // Before an invitation, a warning: the runs, their tool results and the
  // instructions become visible to that person.
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { api } from './api.js'
  import { app } from './state.svelte.js'
  import Icon from './Icon.svelte'

  /** t: the task's page (api.scheduleTask); onchange: re-read it. */
  let { t, onchange = () => {} } = $props()

  const s = $derived(t.sharing)
  let failure = $state('')
  let busy = $state(false)
  let pick = $state('')
  let role = $state('read')
  let confirming = $state(false)
  const pickedName = $derived(s?.members?.find((m) => m.login === pick)?.name ?? pick)

  async function act(fn) {
    busy = true
    failure = ''
    try { const r = await fn(); onchange(); return r } catch (e) { failure = e.message } finally { busy = false }
  }
  async function invite() {
    await act(() => api.taskShare(t.scope, t.path, pick, role, true))
    confirming = false
    pick = ''
    role = 'read'
  }
  const change = (login, r) => act(() => api.taskShare(t.scope, t.path, login, r, false))
  async function revoke(login, name) {
    if (!confirm(`Retirer l'accès de ${name} à cette tâche ? Ses passages ne lui seront plus visibles, pas même dans sa recherche.`)) return
    await act(() => api.taskUnshare(t.scope, t.path, login))
  }
  // Invitations still opening a former owner's runs (a team task changed
  // owner): grouped by that owner; an admin sees all, a former owner hers.
  const past = $derived.by(() => {
    const g = []
    for (const p of s?.past ?? []) {
      let x = g.find((y) => y.owner === p.owner)
      if (!x) g.push((x = { owner: p.owner, owner_name: p.owner_name, list: [] }))
      x.list.push(p)
    }
    return g
  })
  async function revokePast(p) {
    if (!confirm(`Retirer l'accès de ${p.name} aux passages au nom de ${p.owner_name} ? Ils ne lui seront plus visibles, pas même dans sa recherche.`)) return
    await act(() => api.taskUnshare(t.scope, t.path, p.login, undefined, p.owner))
  }
  async function leave() {
    if (!confirm('Quitter cette tâche ? Vous ne verrez plus ses passages.')) return
    const r = await act(() => api.taskUnshare(t.scope, t.path, app.me.login, t.of))
    if (r?.left) goto(`${base}/activite?vue=planifiees`)
  }
</script>

{#if s && (s.manage || s.mine.length || past.length)}
  <div class="box share" aria-label="Partage de la tâche">
    <h2>Partage</h2>
    {#each s.mine as x (x.owner)}
      <p class="sub"><Icon name="users" size={14} /> Partagée par <strong>{x.shared_by_name}</strong>{#if x.owner !== x.shared_by}, pour les passages au nom de <strong>{x.owner_name}</strong>{/if} · vous pouvez {x.role === 'write' ? 'participer à ses passages' : 'lire ses passages'}.</p>
      {#if x.role === 'write'}<p class="sub hint">Ce que vous demandez dans un passage s'exécute avec vos accès à vous ; la tâche, elle, tourne toujours au nom de {x.owner_name}, et ses confirmations l'attendent.</p>{/if}
    {/each}
    {#if s.manage}
      {#if s.on_behalf}<p class="sub hint flow">Tâche d'équipe : en admin, vous partagez les passages au nom de <strong>{s.owner_name}</strong>, pas les vôtres ; {s.owner_name} voit ces partages et peut les retirer.</p>{/if}
      {#if s.shares.length}
        <ul class="people">
          {#each s.shares as p (p.login)}
            <li>
              <span class="who">{p.name}{#if p.shared_by !== s.owner}<span class="by">&nbsp;· par {p.shared_by === app.me?.login ? 'vous' : p.shared_by_name}</span>{/if}</span>
              <select aria-label="Droit de {p.name}" value={p.role} disabled={busy} onchange={(e) => change(p.login, e.currentTarget.value)}>
                <option value="read">Lire</option><option value="write">Participer</option>
              </select>
              <button class="lnk danger" disabled={busy} onclick={() => revoke(p.login, p.name)}>Retirer</button>
            </li>
          {/each}
        </ul>
      {:else}<p class="sub hint">Partagez la tâche pour qu'une personne de l'équipe suive ses passages, passés et à venir.</p>{/if}
      {#if s.members.length}
        {#if !confirming}
          <div class="invite">
            <select aria-label="Membre à inviter" bind:value={pick} disabled={busy}>
              <option value="">Inviter un membre…</option>
              {#each s.members as m (m.login)}<option value={m.login}>{m.name}</option>{/each}
            </select>
            <select aria-label="Droit" bind:value={role} disabled={busy}>
              <option value="read">Lire</option><option value="write">Participer</option>
            </select>
            <button class="btn small" disabled={!pick || busy} onclick={() => (confirming = true)}>Inviter</button>
          </div>
        {:else}
          <div class="warn" role="alertdialog" aria-label="Avant de partager">
            <p><Icon name="alert" size={15} /> <strong>{pickedName}</strong> verra les instructions de la tâche et tous ses passages, passés et à venir, y compris les résultats d'outils qu'ils contiennent (mails, pages, comptabilité…).</p>
            {#if role === 'write'}<p>Participer : {pickedName} pourra écrire dans un passage ; l'assistant agira alors avec ses accès à elle, jamais {s.on_behalf ? `ceux de ${s.owner_name}` : 'les vôtres'}.{#if !s.on_behalf} La tâche continue de tourner en votre nom ; ses confirmations vous attendent, vous seule.{/if}</p>{:else}<p>Lire : elle ne pourra rien y écrire.</p>{/if}
            {#if s.on_behalf}<p>La tâche continue de tourner au nom de {s.owner_name} ; ses confirmations l'attendent, elle seule.</p>{/if}
            <div class="actions">
              <button class="btn small" disabled={busy} onclick={invite}>Partager</button>
              <button class="lnk" disabled={busy} onclick={() => (confirming = false)}>Annuler</button>
            </div>
          </div>
        {/if}
      {/if}
    {:else if s.mine.length}
      <button class="lnk danger" disabled={busy} onclick={leave}>Quitter la tâche</button>
    {/if}
    {#each past as g (g.owner)}
      <div class="past" aria-label="Partages des passages au nom de {g.owner_name}">
        <p class="sub">Passages au nom de <strong>{g.owner === app.me?.login ? 'vous' : g.owner_name}</strong> <span class="tag">ancien propriétaire</span></p>
        <ul class="people">
          {#each g.list as p (p.login)}
            <li>
              <span class="who">{p.name}<span class="by">&nbsp;· {p.role === 'write' ? 'participer' : 'lire'}{#if p.shared_by !== p.owner} · par {p.shared_by === app.me?.login ? 'vous' : p.shared_by_name}{/if}</span></span>
              <button class="lnk danger" disabled={busy} onclick={() => revokePast(p)}>Retirer</button>
            </li>
          {/each}
        </ul>
      </div>
    {/each}
    {#if past.length}<p class="sub hint flow">La tâche a changé de propriétaire : ces partages ouvrent encore ses anciens passages. Retirez-les quand ils ne servent plus.</p>{/if}
    {#if failure}<p class="fail">{failure}</p>{/if}
  </div>
{/if}

<style>
  .box { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 12px 14px; display: grid; gap: 8px; align-content: start; min-width: 0; }
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 0; }
  p { margin: 0; }
  .sub { font-size: 13px; color: var(--muted); display: flex; gap: 6px; align-items: baseline; flex-wrap: wrap; }
  .hint { font-size: 12.5px; }
  .flow { display: block; }
  .people { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .people li { display: flex; align-items: center; gap: 6px; font-size: 13px; min-width: 0; }
  .who { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); }
  .by { color: var(--muted); font-size: 12px; }
  .past { display: grid; gap: 4px; border-top: 1px solid var(--line); padding-top: 8px; }
  .tag { font-size: 11px; color: var(--faint); border: 1px solid var(--line); border-radius: 999px; padding: 0 6px; }
  select { font: inherit; font-size: 12.5px; padding: 3px 4px; border: 1px solid var(--line); border-radius: 7px; background: var(--surface); color: var(--ink); min-width: 0; }
  .invite { display: flex; gap: 6px; flex-wrap: wrap; }
  .invite select:first-child { flex: 1 1 120px; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .warn { border: 1px solid color-mix(in srgb, var(--wg-warn) 50%, var(--line)); background: color-mix(in srgb, var(--wg-warn) 10%, transparent); border-radius: 10px; padding: 10px; display: grid; gap: 6px; font-size: 13px; }
  .warn p { line-height: 1.45; }
  .actions { display: flex; gap: 10px; align-items: center; }
  .lnk { border: 0; background: none; padding: 0; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; justify-self: start; }
  .lnk.danger { color: var(--danger); }
  .fail { font-size: 13px; color: var(--danger); }
</style>
