<script>
  // The code workspace's drawer, under the chat in its column (vm.svelte.js).
  // Always in the layout: hiding it keeps the machine running; the iframe is
  // only made again when the machine (re)starts. Two tabs: the terminal (the
  // frame) and the files (Editor.svelte, over the frame, loaded on first
  // use); the machine's size (Réglages: next start).
  import { vm, cur, STATES, start, show, setFrame, setServerFrame, openServer, loadHost, chooseHost, vmLimits, loadVmConfig, saveVmConfig } from './vm.svelte.js'
  import { app } from './state.svelte.js'
  import { tasks } from './tasks.svelte.js'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  // The machine of the conversation on screen (docs/BACKGROUND.md §6b):
  // this browser's or the server's, when the team may choose.
  $effect(() => {
    const t = tasks.viewing
    if (app.me?.server_chat) loadHost(t)
  })
  const choice = $derived(vm.choice?.available ? vm.choice : null)
  const server = $derived(vm.host === 'server')
  let hostError = $state('')
  async function pick(h) {
    if (!choice || h === vm.host) return
    hostError = ''
    try { await chooseHost(choice.threadId, h) } catch (e) { hostError = e.message }
  }
  async function pickDefault(h) {
    hostError = ''
    try { await chooseHost(choice?.threadId, h, true) } catch (e) { hostError = e.message }
  }
  const pickTitle = $derived(!choice ? '' : choice.fixed ? 'Une tâche planifiée ou de fond utilise toujours la machine serveur'
    : !choice.can_change ? 'Seule la personne à qui est la conversation choisit sa machine'
    : choice.threadId ? 'La machine de cette conversation (les fichiers ne passent pas de l\'une à l\'autre : par git)'
    : 'La machine des nouvelles conversations (votre choix par défaut)')

  let tab = $state('term')
  let editor = $state(null) // Editor.svelte, imported when first shown
  function showTab(t) {
    tab = t
    if (t === 'files' && !editor) import('./Editor.svelte').then((m) => (editor = m.default))
  }

  // The machine's size (frame.js applies it at boot).
  const login = $derived(app.me?.login ?? 'user')
  let settings = $state(null) // the form while open
  const limits = vmLimits()
  const CPUS = [1, 2, 3, 4].filter((n) => n <= limits.cpus)
  const MEMS = [512, 1024, 1536, 2048, 3072, 4096].filter((m) => m <= limits.memoryMiB)
  const DISKS = [[0, 'Taille de base'], [2, '2 Go'], [4, '4 Go'], [8, '8 Go'], [16, '16 Go']]
  const mem = (m) => (m >= 1024 ? `${m / 1024} Go` : `${m} Mo`)
  function openSettings() { settings = settings ? null : loadVmConfig(login) }
  function saveSettings(restart) {
    saveVmConfig(login, settings)
    settings = null
    if (restart && vm.src) start()
  }

  const HEIGHT_KEY = 'wgd-vm-height'
  const clamp = (h) => Math.round(Math.min(Math.max(h, 120), Math.max(160, innerHeight - 80)))
  let height = $state(clamp(Number(localStorage.getItem(HEIGHT_KEY)) || innerHeight * 0.45))
  let dragging = $state(false)

  function set(h) {
    height = clamp(h)
    try { localStorage.setItem(HEIGHT_KEY, String(height)) } catch {}
  }

  function drag(e) {
    e.preventDefault()
    const g = e.currentTarget
    g.setPointerCapture(e.pointerId)
    dragging = true
    const y0 = e.clientY, h0 = height
    const move = (ev) => set(h0 + (y0 - ev.clientY))
    const up = () => {
      dragging = false
      g.removeEventListener('pointermove', move)
      g.removeEventListener('pointerup', up)
      g.removeEventListener('pointercancel', up)
    }
    g.addEventListener('pointermove', move)
    g.addEventListener('pointerup', up)
    g.addEventListener('pointercancel', up)
  }

  function keys(e) {
    const step = e.shiftKey ? 80 : 20
    if (e.key === 'ArrowUp') { e.preventDefault(); set(height + step) }
    if (e.key === 'ArrowDown') { e.preventDefault(); set(height - step) }
  }

  async function reset() {
    if (server) {
      if (!confirm('Réinitialiser la machine serveur ?\n\nTout ce qu\'elle contient (fichiers, paquets installés) est effacé du serveur, et elle repart de l\'image de base. Le travail poussé sur git n\'est pas touché.')) return
      try {
        await api.serverVmReset()
        vm.srv.src = null
        openServer()
      } catch (e) { hostError = e.message }
      return
    }
    if (!confirm('Réinitialiser la machine ?\n\nTout ce qu\'elle contient (fichiers, paquets installés) est effacé de ce navigateur, et elle repart de l\'image de base. Le travail poussé sur git n\'est pas touché.')) return
    start(true)
  }

  function frame(el) {
    setFrame(el)
    return () => setFrame(null)
  }
  function srvFrame(el) {
    setServerFrame(el)
    return () => setServerFrame(null)
  }
</script>

<svelte:window onresize={() => (height = clamp(height))} />

<section class="drawer" class:dragging hidden={!vm.open} style="height:{height}px" aria-label="Terminal">
  <div class="grip" role="separator" aria-orientation="horizontal" aria-label="Hauteur du terminal" aria-valuenow={height}
    title="Glisser pour changer la hauteur" tabindex="0"
    onpointerdown={drag} ondblclick={() => set(innerHeight * 0.45)} onkeydown={keys}></div>
  <div class="bar">
    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={tab === 'term'} class:on={tab === 'term'} onclick={() => showTab('term')}><Icon name="terminal" size={15} /> <span>Terminal</span></button>
      <button role="tab" aria-selected={tab === 'files'} class:on={tab === 'files'} onclick={() => showTab('files')}><Icon name="file" size={15} /> <span>Fichiers</span></button>
    </div>
    {#if choice}
      <div class="host" role="radiogroup" aria-label="Machine" title={pickTitle}>
        <button role="radio" aria-checked={!server} class:on={!server} disabled={!choice.can_change} onclick={() => pick('tab')}><Icon name="globe" size={14} /> <span>Navigateur</span></button>
        <button role="radio" aria-checked={server} class:on={server} disabled={!choice.can_change} onclick={() => pick('server')}><Icon name="server" size={14} /> <span>Serveur</span></button>
      </div>
    {/if}
    <span class="state" data-state={cur().state}><span class="dot"></span>{hostError || cur().text || STATES[cur().state] || ''}</span>
    <button class="reset" title={server ? 'La machine serveur, et votre machine par défaut' : 'Taille de la machine : processeurs, mémoire, disque'} aria-expanded={!!settings} onclick={openSettings}>
      <Icon name="sliders" size={14} /> <span>Réglages</span>
    </button>
    <button class="ghost" title="Effacer la machine (fichiers, paquets installés) et repartir de l'image de base" onclick={reset}>
      <Icon name="reset" size={14} /> <span>Réinitialiser</span>
    </button>
    <button class="close" aria-label="Fermer le terminal" title="Fermer (la machine continue)" onclick={() => show(false)}><Icon name="close" size={16} /></button>
  </div>
  {#if settings}
    <form class="settings" onsubmit={(e) => { e.preventDefault(); saveSettings(false) }}>
      {#if choice}
        <label>Par défaut, mes conversations
          <select value={choice.default} onchange={(e) => pickDefault(e.currentTarget.value)}>
            <option value="tab">Navigateur</option>
            <option value="server">Serveur</option>
          </select>
        </label>
      {/if}
      {#if server}
        <p>La machine serveur a une taille fixe, réglée pour l'équipe. Ses fichiers restent sur le serveur, à part de ceux de ce navigateur : passez de l'une à l'autre par git. Elle s'arrête après quelques minutes sans activité ; le shell ouvert ici reste tant qu'elle tourne.</p>
        <div class="actions"><button type="button" class="btn ghost" onclick={() => (settings = null)}>Fermer</button></div>
      {:else}
      <label>Processeurs
        <select bind:value={settings.cpus}>{#each CPUS as n}<option value={n}>{n}</option>{/each}</select>
      </label>
      <label>Mémoire
        <select bind:value={settings.memoryMiB}>{#each MEMS as m}<option value={m}>{mem(m)}</option>{/each}</select>
      </label>
      <label>Disque
        <select bind:value={settings.diskGiB}>{#each DISKS as [v, t]}<option value={v}>{t}</option>{/each}</select>
      </label>
      <p>Pris en compte au prochain démarrage de la machine, dans ce navigateur seulement (selon cet appareil : {limits.cpus} processeur{limits.cpus > 1 ? 's' : ''}, {mem(limits.memoryMiB)} au plus). Le disque ne rétrécit jamais : pour le réduire, « Réinitialiser ».</p>
      <div class="actions">
        <button type="submit" class="btn">Enregistrer</button>
        {#if vm.src}<button type="button" class="btn ghost" onclick={() => saveSettings(true)} title="Les fichiers sont gardés ; les programmes en cours s'arrêtent">Enregistrer et redémarrer</button>{/if}
        <button type="button" class="btn ghost" onclick={() => (settings = null)}>Annuler</button>
      </div>
      {/if}
    </form>
  {/if}
  {#if cur().src || vm.src}
    <!-- Both machines stay in the layout once started (the browser's runs in
         its frame); the drawer shows the one of the conversation. -->
    <div class="body" class:gone={!cur().src}>
      {#if vm.src}
        {#key vm.gen}
          <iframe src={vm.src} title="Espace de code" {@attach frame} class:under={tab === 'files' || server} class:away={server}></iframe>
        {/key}
      {/if}
      {#if vm.srv.src}
        {#key vm.srv.gen}
          <iframe src={vm.srv.src} title="Machine serveur" {@attach srvFrame} class:under={tab === 'files' || !server} class:away={!server}></iframe>
        {/key}
      {/if}
      {#if tab === 'files' && editor}{@const Editor = editor}{#key vm.host}<Editor />{/key}{/if}
    </div>
  {/if}
  {#if !cur().src}
    <div class="off">
      {#if server}
        <p>La machine serveur de cette conversation. Ses fichiers sont gardés sur le serveur.</p>
        <button class="btn" onclick={() => openServer()}>Ouvrir la console</button>
      {:else}
        <p>La machine est éteinte. Ses fichiers sont gardés dans ce navigateur.</p>
        <button class="btn" onclick={() => start()}>Démarrer</button>
      {/if}
    </div>
  {/if}
</section>

<style>
  /* Sized by its own width (the sidebar takes 276px above 860px): its labels go before it overflows (QA #42). */
  .drawer { position: relative; flex: none; z-index: 5; display: flex; flex-direction: column; container-type: inline-size;
    background: var(--wg-code-bg); border-top: 1px solid var(--wg-code-line); }
  .drawer[hidden] { display: none; }
  .grip { position: absolute; left: 0; right: 0; top: -4px; height: 9px; cursor: ns-resize; z-index: 1; touch-action: none; }
  .grip::after { content: ""; position: absolute; left: 50%; top: 3px; width: 40px; height: 4px; margin-left: -20px;
    border-radius: 2px; background: var(--wg-code-note); opacity: 0; transition: opacity .15s; }
  .drawer:hover .grip::after, .dragging .grip::after, .grip:focus-visible::after { opacity: .6; }
  .grip:focus-visible { outline: none; }
  .dragging iframe { pointer-events: none; }
  .bar { display: flex; align-items: center; gap: 8px; height: 38px; padding: 0 6px 0 14px; flex: none;
    background: var(--wg-code-head); color: var(--wg-text); font-size: 13px; font-weight: 500; border-bottom: 1px solid var(--wg-code-line); }
  .state { display: inline-flex; align-items: center; gap: 6px; min-width: 0; color: var(--wg-code-note); font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--wg-faint); flex: none; }
  .state[data-state='booting'] .dot { background: var(--wg-warn); animation: pulse 1s infinite alternate; }
  .state[data-state='ready'] .dot { background: var(--wg-ok); }
  .state[data-state='error'] .dot { background: var(--wg-error); }
  @keyframes pulse { to { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { .dot { animation: none !important; } }
  .bar button { display: inline-flex; align-items: center; justify-content: center; gap: 6px; height: 28px; border: 0; border-radius: 8px;
    background: transparent; color: var(--wg-code-note); cursor: pointer; font: inherit; font-size: 12px; }
  .bar button:hover { background: var(--wg-surface); color: var(--wg-text); }
  .bar button:focus-visible { outline: 2px solid var(--wg-accent-3); outline-offset: 1px; }
  .reset { margin-left: auto; padding: 0 8px; }
  .ghost { padding: 0 8px; }
  .close { width: 28px; }
  .tabs { display: flex; gap: 2px; margin-left: -8px; }
  .tabs button { padding: 0 9px; font-size: 13px; font-weight: 500; }
  .tabs button.on { background: var(--wg-surface); color: var(--wg-text); }
  .settings { display: flex; flex-wrap: wrap; align-items: flex-end; gap: 10px 16px; padding: 10px 14px; background: var(--wg-code-head); border-bottom: 1px solid var(--wg-code-line); color: var(--wg-text); font-size: 13px; flex: none; }
  .settings label { display: grid; gap: 4px; color: var(--wg-code-note); font-size: 12px; }
  .settings select { height: 30px; min-width: 110px; border: 1px solid var(--wg-code-line); border-radius: 7px; background: var(--wg-code-bg); color: var(--wg-code-text); font: inherit; font-size: 13px; padding: 0 6px; }
  .settings p { flex-basis: 100%; margin: 0; color: var(--wg-code-note); font-size: 12px; }
  .settings .actions { display: flex; gap: 8px; flex-wrap: wrap; }
  .settings .btn { height: 30px; font-size: 13px; }
  .settings .btn.ghost { background: transparent; color: var(--wg-text); box-shadow: inset 0 0 0 1px var(--wg-code-line); }
  .body { position: relative; flex: 1; min-height: 0; display: flex; }
  iframe { flex: 1; width: 100%; min-height: 0; border: 0; display: block; }
  /* Under the editor: still there (the machine runs in it), not in the way. */
  iframe.under { visibility: hidden; }
  /* The other machine's frame: kept running, out of the layout. */
  iframe.away { position: absolute; inset: 0; }
  .body.gone { display: none; }
  .host { display: inline-flex; gap: 2px; padding: 2px; border-radius: 9px; background: var(--wg-code-bg); box-shadow: inset 0 0 0 1px var(--wg-code-line); flex: none; }
  .host button { height: 24px; padding: 0 8px; border-radius: 7px; }
  .host button.on { background: var(--wg-surface); color: var(--wg-text); }
  .host button:disabled { cursor: default; opacity: .7; }
  .host button:disabled:not(.on):hover { background: transparent; color: var(--wg-code-note); }
  .off { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; color: var(--wg-code-note); font-size: 14px; padding: 16px; text-align: center; }
  .off p { margin: 0; }
  @container (max-width: 720px) { .reset span, .ghost span, .host span { display: none; } }
  @container (max-width: 480px) { .tabs span { display: none; } }
</style>
