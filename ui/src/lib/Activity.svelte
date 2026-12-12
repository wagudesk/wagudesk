<script>
  // « Activité » (audit 1C/4C): everything the assistant does besides the
  // conversations, in one page. Aperçu (what waits for me, what runs, what
  // is new), Tâches (all, with their filters), Notifications, Planifiées
  // (and the server machine), Journal (the sensitive actions: who asked,
  // who approved, what happened; Journal.svelte). The tab is in the address (?vue=): the old
  // /tasks and /notifications land on theirs.
  import { page } from '$app/state'
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { app } from './state.svelte.js'
  import { tasks, notes, count } from './tasks.svelte.js'
  import Tasks from './Tasks.svelte'
  import Notifications from './Notifications.svelte'
  import Journal from './Journal.svelte'
  import Schedules from './Schedules.svelte'
  import ServerMachine from './ServerMachine.svelte'
  import Icon from './Icon.svelte'

  const TABS = [
    ['apercu', 'Aperçu', 'spark'],
    ['taches', 'Tâches', 'tasks'],
    ['notifications', 'Notifications', 'bell'],
    ['planifiees', 'Planifiées', 'clock'],
    ['journal', 'Journal', 'shield'],
  ]
  const tab = $derived(TABS.some(([k]) => k === page.url.searchParams.get('vue')) ? page.url.searchParams.get('vue') : 'apercu')
  const c = $derived(count())
  const badge = (k) => (k === 'apercu' ? c.waiting : k === 'taches' ? c.running : k === 'notifications' ? notes.unread : 0)
  function show(k) {
    goto(`${base}/activite${k === 'apercu' ? '' : `?vue=${k}`}`, { replaceState: true, keepFocus: true, noScroll: true })
  }
</script>

<section class="activity">
  <h1>Activité</h1>
  <div class="tabs" role="tablist" aria-label="Activité">
    {#each TABS as [k, label, icon] (k)}
      <button role="tab" aria-selected={tab === k} class:on={tab === k} onclick={() => show(k)}>
        <Icon name={icon} size={14} /> {label}
        {#if badge(k)}<span class="n" class:warn={k === 'apercu'}>{badge(k)}</span>{/if}
      </button>
    {/each}
  </div>

  {#if tab === 'apercu'}
    <div class="overview">
      {#if tasks.loaded && notes.loaded && !c.waiting && !c.running && !notes.unread}
        <p class="calm">Rien n'attend votre attention : aucune tâche en cours ni à confirmer, rien de nouveau. Les tâches planifiées sont dans l'onglet « Planifiées », l'historique dans « Tâches ».</p>
      {:else}
        <Tasks embedded show="active" />
        {#if notes.unread}
          <div class="part">
            <div class="head"><h2>Nouveau</h2><button class="link" onclick={() => show('notifications')}>Toutes les notifications</button></div>
            <Notifications embedded unreadOnly limit={6} />
          </div>
        {/if}
      {/if}
    </div>
  {:else if tab === 'taches'}
    <Tasks embedded />
  {:else if tab === 'notifications'}
    <Notifications embedded />
  {:else if tab === 'journal'}
    <Journal />
  {:else}
    <Schedules />
    {#if app.me?.server_vm}<ServerMachine />{/if}
  {/if}
</section>

<style>
  .activity { width: 100%; max-width: 780px; margin: 0 auto; padding: 24px 20px; overflow-y: auto; display: grid; gap: 14px; align-content: start; }
  h1 { font: 600 24px var(--title); margin: 0; }
  .tabs { display: flex; gap: 4px; flex-wrap: wrap; border-bottom: 1px solid var(--line); }
  .tabs button { display: inline-flex; align-items: center; gap: 6px; padding: 8px 12px; border: 0; border-bottom: 2px solid transparent; background: none; color: var(--muted); font: inherit; font-size: 14px; cursor: pointer; margin-bottom: -1px; }
  .tabs button:hover { color: var(--ink); }
  .tabs button.on { color: var(--accent-text); border-bottom-color: var(--accent); }
  .n { background: var(--sand-2, var(--sand)); border-radius: 999px; padding: 0 7px; font-size: 12px; color: var(--muted); }
  .n.warn { background: var(--accent); color: var(--on-accent); }
  .overview { display: grid; gap: 8px; }
  .part { display: grid; gap: 4px; }
  .head { display: flex; align-items: baseline; justify-content: space-between; gap: 10px; margin-top: 10px; }
  h2 { font-size: 13px; font-weight: 600; color: var(--faint); margin: 0; }
  .link { border: 0; background: none; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; padding: 0; }
  .calm { color: var(--muted); font-size: 14px; margin: 8px 0 0; }
</style>
