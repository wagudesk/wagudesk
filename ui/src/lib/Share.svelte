<script>
  // « Partage » of the side panel (docs/BACKLOG.md 09, agent/src/share.rs):
  // the owner invites a member to read or take part, gives the follow-up,
  // takes an invitation back; an invitee sees who shared it and may leave.
  // Before an invitation, a warning: the whole thread, its tool results
  // included, becomes visible to that person.
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { api } from './api.js'
  import { app, refreshThreads } from './state.svelte.js'
  import Icon from './Icon.svelte'

  /** onchange: the sharing changed (the thread re-reads its people). */
  let { id, onchange = () => {} } = $props()

  let s = $state(null)
  let failure = $state('')
  let busy = $state(false)
  let pick = $state('')
  let role = $state('read')
  let confirming = $state(false)

  const ROLE = { read: 'Lire', write: 'Participer' }
  const pickedName = $derived(s?.members?.find((m) => m.login === pick)?.name ?? pick)
  // A task's run: its page (a whole task is shared there).
  const taskHref = $derived(s?.task?.path ? `${base}/activite/tache?${new URLSearchParams({ scope: s.task.scope, path: s.task.path, ...(s.task.of && s.task.of !== app.me?.login ? { of: s.task.of } : {}) })}` : '')

  async function load() {
    try { s = await api.shares(id); failure = '' } catch (e) { failure = e.message }
  }
  $effect(() => { id; load() })

  async function act(fn) {
    busy = true
    failure = ''
    try {
      const r = await fn()
      if (r?.shares) s = r
      onchange()
      refreshThreads()
      return r
    } catch (e) { failure = e.message } finally { busy = false }
  }

  async function invite() {
    await act(() => api.share(id, pick, role, true))
    confirming = false
    pick = ''
    role = 'read'
  }
  const change = (login, r) => act(() => api.share(id, login, r, false))
  async function revoke(login, name) {
    if (!confirm(`Retirer l'accès de ${name} ? La conversation et ses résultats ne lui seront plus visibles, pas même dans sa recherche.`)) return
    await act(() => api.unshare(id, login))
  }
  const setFollow = (login) => act(() => api.follow(id, login || null))
  async function leave() {
    if (!confirm('Quitter cette conversation ? Vous ne la verrez plus.')) return
    const r = await act(() => api.unshare(id, app.me.login))
    if (r?.left) goto(`${base}/`)
  }
</script>

{#if s && (s.manage || s.shares.length || s.role !== 'owner' || s.kind === 'sub')}
  <section class="share" aria-label="Partage">
    <h2>Partage</h2>
    {#if s.role !== 'owner'}
      <p class="sub"><Icon name="users" size={14} /> {s.via === 'parent' ? 'Sous-agent d\'une conversation partagée par' : s.via === 'task' ? 'Passage d\'une tâche partagée par' : 'Partagée par'} <strong>{s.owner_name}</strong> · vous pouvez {s.role === 'write' ? 'participer' : 'lire'}.</p>
      {#if s.role === 'write'}<p class="sub hint">Ce que vous demandez ici s'exécute avec vos accès à vous, pas ceux de {s.owner_name}, et reste visible de toutes les personnes de la conversation.</p>{/if}
    {/if}
    {#if s.shares.length}
      <ul class="people">
        {#if s.role !== 'owner'}<li><span class="who">{s.owner_name}</span><span class="r">a créé la conversation</span></li>{/if}
        {#each s.shares as p (p.login)}
          <li>
            <span class="who">{p.login === app.me?.login ? 'Vous' : p.name}</span>
            {#if s.manage}
              <select aria-label="Droit de {p.name}" value={p.role} disabled={busy} onchange={(e) => change(p.login, e.currentTarget.value)}>
                <option value="read">Lire</option><option value="write">Participer</option>
              </select>
              <button class="lnk danger" disabled={busy} onclick={() => revoke(p.login, p.name)}>Retirer</button>
            {:else}
              <span class="r">{ROLE[p.role] ?? p.role}</span>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if s.manage && s.shares.length}
      <label class="row">Suivi
        <select aria-label="Qui assure le suivi" value={s.follow ?? ''} disabled={busy} onchange={(e) => setFollow(e.currentTarget.value)}>
          <option value="">Personne en particulier</option>
          <option value={app.me?.login}>Vous</option>
          {#each s.shares as p (p.login)}<option value={p.login}>{p.name}</option>{/each}
        </select>
      </label>
    {:else if s.follow}
      <p class="sub">Suivi : <strong>{s.follow === app.me?.login ? 'vous' : s.follow_name}</strong></p>
    {/if}
    {#if s.manage && s.members.length}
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
          <p><Icon name="alert" size={15} /> <strong>{pickedName}</strong> verra toute la conversation, y compris les résultats d'outils qu'elle contient (mails, pages, comptabilité…).</p>
          {#if role === 'write'}<p>Participer : {pickedName} pourra écrire ici et y joindre des fichiers ; l'assistant agira alors avec ses accès à elle, jamais les vôtres. Elle ne pourra ni partager, ni supprimer la conversation, ni répondre à vos confirmations.</p>{:else}<p>Lire : elle ne pourra rien y écrire.</p>{/if}
          <div class="actions">
            <button class="btn small" disabled={busy} onclick={invite}>Partager</button>
            <button class="lnk" disabled={busy} onclick={() => (confirming = false)}>Annuler</button>
          </div>
        </div>
      {/if}
    {:else if s.role === 'owner' && s.kind === 'sub'}
      <p class="none">Un sous-agent ne se partage pas seul : il se lit avec la conversation qui l'a lancé.</p>
    {/if}
    {#if taskHref}<p class="sub hint">{s.role === 'owner' ? 'Pour partager tous les passages de la tâche, passés et à venir :' : s.via === 'task' ? 'Pour la quitter :' : 'La tâche :'} <a href={taskHref}>page de la tâche</a></p>{/if}
    {#if s.role !== 'owner' && s.via !== 'task' && s.via !== 'parent'}<button class="lnk danger" disabled={busy} onclick={leave}>Quitter la conversation</button>{/if}
    {#if failure}<p class="fail">{failure}</p>{/if}
  </section>
{/if}

<style>
  section { padding: 10px 0; border-bottom: 1px solid var(--line); display: grid; gap: 8px; }
  h2 { margin: 0; font-size: 12px; font-weight: 600; color: var(--faint); }
  p { margin: 0; }
  .sub { font-size: 13px; color: var(--muted); display: flex; gap: 6px; align-items: baseline; flex-wrap: wrap; }
  .hint { font-size: 12.5px; }
  .people { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .people li { display: flex; align-items: center; gap: 6px; font-size: 13px; min-width: 0; }
  .who { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); }
  .r { color: var(--muted); font-size: 12.5px; }
  select { font: inherit; font-size: 12.5px; padding: 3px 4px; border: 1px solid var(--line); border-radius: 7px; background: var(--surface); color: var(--ink); min-width: 0; }
  .row { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--muted); }
  .row select { flex: 1; }
  .invite { display: flex; gap: 6px; flex-wrap: wrap; }
  .invite select:first-child { flex: 1 1 120px; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; }
  .warn { border: 1px solid color-mix(in srgb, var(--wg-warn) 50%, var(--line)); background: color-mix(in srgb, var(--wg-warn) 10%, transparent); border-radius: 10px; padding: 10px; display: grid; gap: 6px; font-size: 13px; }
  .warn p { line-height: 1.45; }
  .actions { display: flex; gap: 10px; align-items: center; }
  .lnk { border: 0; background: none; padding: 0; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; justify-self: start; }
  .lnk.danger { color: var(--danger); }
  .none { font-size: 13px; color: var(--faint); }
  .fail { font-size: 13px; color: var(--danger); }
</style>
