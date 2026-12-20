<script>
  // The conversation's side panel: where the run stands (in progress,
  // waiting for a yes, messages queued for the next step), the team's
  // credit, the links and files of this thread, and how actions show.
  // A column on a wide screen, a drawer over the chat on a phone.
  import Icon from './Icon.svelte'
  import { api, size } from './api.js'
  import { app } from './state.svelte.js'
  import { prefs, setPref, narrow, TOOL_MODES } from './prefs.svelte.js'
  import { toolLabel } from './tools.js'
  import Share from './Share.svelte'

  /** gatesFor: the name of whom the open gates wait for, when not me (a shared thread); onshare: its sharing changed; nameOf: a login's name (a shared thread: who attached each file). */
  let { id, messages = [], running = false, gates = [], queued = [], failure = '', files = [], gatesFor = null, onshare = () => {}, nameOf = null } = $props()

  const close = () => setPref('panel', false)

  // The call running now: the last one since the user's last message,
  // without its result.
  const calls = $derived.by(() => {
    const names = new Map(), done = new Set()
    let last = null, count = 0
    for (const m of messages) {
      if (m.role === 'user' && m.parts.some((p) => p.type !== 'tool_result')) last = null
      for (const p of m.parts) {
        if (p.type === 'tool_call') { names.set(p.id, p.name); last = p; count++ }
        else if (p.type === 'tool_result') done.add(p.id)
      }
    }
    return { names, current: running && last && !done.has(last.id) ? toolLabel(last.name, last.args).label : null, count }
  })

  // The run's steps (audit 9C): the actions since the last message of the
  // user's, each with how it went (done, failed, waiting for a yes, going).
  const steps = $derived.by(() => {
    const out = [], results = new Map(), gated = new Set(gates.map((g) => g.id))
    for (const m of messages) for (const p of m.parts) if (p.type === 'tool_result') results.set(p.id, p)
    for (const m of messages) {
      if (m.role === 'user' && m.parts.some((p) => p.type === 'text')) out.length = 0
      for (const p of m.parts) {
        if (p.type !== 'tool_call') continue
        const r = results.get(p.id)
        out.push({ id: p.id, label: toolLabel(p.name, p.args).label, state: r ? (r.ok ? 'ok' : 'fail') : gated.has(p.id) ? 'wait' : running ? 'run' : 'cut' })
      }
    }
    return out.slice(-25)
  })

  // Links in the answers and the tools' results (newest first, once each).
  const URL_RE = /https?:\/\/[^\s<>"'`)\]}]+/g
  const links = $derived.by(() => {
    const seen = new Map()
    for (const m of messages) for (const p of m.parts) {
      const fromTool = p.type === 'tool_result'
      if (!(fromTool || (p.type === 'text' && m.role === 'assistant'))) continue
      for (let u of p.text?.match(URL_RE) ?? []) {
        u = u.replace(/[.,;:!?'*_]+$/, '')
        let url
        try { url = new URL(u) } catch { continue }
        const tool = fromTool ? calls.names.get(p.id) ?? '' : ''
        seen.delete(url.href)
        seen.set(url.href, { href: url.href, host: url.host, path: (url.pathname + url.search).replace(/^\/$/, ''), preview: /preview|apercu/i.test(tool) || /^preview|\.preview\./i.test(url.host) })
      }
    }
    return [...seen.values()].reverse().slice(0, 15)
  })

  const money = (n) => `${(Math.round(n * 100) / 100).toFixed(2).replace('.', ',')} $`
  const credit = $derived.by(() => {
    const c = app.credit
    if (!c || typeof c.remaining !== 'number' || typeof c.limit !== 'number' || c.limit <= 0) return null
    const left = Math.max(0, c.remaining)
    return { left: money(left), limit: money(c.limit), pct: Math.round(Math.min(1, left / c.limit) * 100), low: left / c.limit < 0.25 }
  })

  function jump(call) {
    document.getElementById(`call-${call}`)?.scrollIntoView({ behavior: 'smooth', block: 'center' })
    if (narrow()) close()
  }
</script>

<!-- A phone: Esc closes the drawer (the menu first, when it is open over it: +layout.svelte). -->
<svelte:window onkeydown={(e) => { if (e.key === 'Escape' && !e.defaultPrevented && !app.side && narrow()) close() }} />
<button class="scrim" aria-label="Fermer le panneau" onclick={close}></button>
<aside class="panel" aria-label="Informations de la conversation">
  <header><strong>Infos</strong><button class="icon" aria-label="Fermer le panneau" title="Fermer" onclick={close}><Icon name="close" size={16} /></button></header>
  <div class="body">
    <section>
      <h2>État</h2>
      {#if running}
        <p class="st run"><span class="spin"></span>{calls.current ? `En cours : ${calls.current}` : 'Wagu répond…'}</p>
      {:else if gates.length}
        <p class="st wait"><Icon name="shield" size={14} /> {gatesFor ? `En attente de l'accord de ${gatesFor}` : 'En attente de votre accord'}</p>
        <ul class="list">
          {#each gates as g (g.id)}<li><button class="lnk" onclick={() => jump(g.id)}>{toolLabel(g.name, g.args).label}</button></li>{/each}
        </ul>
      {:else if failure}
        <p class="st fail"><Icon name="alert" size={14} /> La dernière réponse a échoué</p>
      {:else}
        <p class="st idle"><Icon name="check" size={14} /> Au repos</p>
      {/if}
      {#if queued.length}<p class="sub">{queued.length === 1 ? '1 message attend' : `${queued.length} messages attendent`} la prochaine étape.</p>{/if}
      {#if calls.count}<p class="sub">{calls.count === 1 ? '1 action' : `${calls.count} actions`} dans cette conversation.</p>{/if}
    </section>

    <Share {id} onchange={onshare} />

    {#if steps.length}
      <section>
        <h2>Déroulé</h2>
        <ol class="steps">
          {#each steps as st (st.id)}
            <li data-state={st.state}><button class="lnk" onclick={() => jump(st.id)}><span class="mark" aria-hidden="true">{st.state === 'ok' ? '✓' : st.state === 'fail' ? '✗' : st.state === 'wait' ? '!' : st.state === 'run' ? '…' : '–'}</span>{st.label}</button></li>
          {/each}
        </ol>
      </section>
    {/if}

    {#if credit}
      <section>
        <h2>Crédit IA de l'équipe</h2>
        <div class="credit" class:low={credit.low}><span class="gauge"><span style="width:{credit.pct}%"></span></span><span>{credit.left} sur {credit.limit}</span></div>
      </section>
    {/if}

    <section>
      <h2>Liens</h2>
      {#if links.length}
        <ul class="list">
          {#each links as l (l.href)}
            <li><a href={l.href} target="_blank" rel="noopener noreferrer" title={l.href}><Icon name="link" size={14} /><span class="host">{l.host}</span><span class="path">{l.path}</span>{#if l.preview}<span class="tag">Aperçu</span>{/if}</a></li>
          {/each}
        </ul>
      {:else}<p class="none">Les liens de la conversation (aperçus, pages) apparaîtront ici.</p>{/if}
    </section>

    {#if app.me?.files}
      <section>
        <h2>Fichiers</h2>
        {#if files.length}
          <ul class="list">
            {#each [...files].reverse() as f (f.id)}
              <li><a href={api.file(id, f.id)} target="_blank" rel="noopener" title={f.name}><Icon name="file" size={14} /><span class="path">{f.name}</span>{#if nameOf && f.author && f.author !== app.me?.login}<span class="size by">{nameOf(f.author)}</span>{/if}<span class="size">{size(f.size)}</span></a></li>
            {/each}
          </ul>
        {:else}<p class="none">Les fichiers joints à cette conversation apparaîtront ici.</p>{/if}
      </section>
    {/if}

    <section>
      <h2>Affichage des actions</h2>
      <div class="seg" role="radiogroup" aria-label="Affichage des actions">
        {#each TOOL_MODES as [mode, label]}
          <button role="radio" aria-checked={prefs.tools === mode} class:on={prefs.tools === mode} onclick={() => setPref('tools', mode)}>{label}</button>
        {/each}
      </div>
      <p class="sub">{prefs.tools === 'open' ? 'Le détail de chaque action, toujours ouvert.' : prefs.tools === 'compact' ? 'Une ligne pour les actions et réflexions qui se suivent.' : 'Une ligne par action, le détail sur demande.'}</p>
    </section>
  </div>
</aside>

<style>
  .steps { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; font-size: 13px; }
  .steps .lnk { display: flex; gap: 8px; align-items: center; width: 100%; text-align: left; }
  .mark { width: 16px; flex: none; text-align: center; font-weight: 700; color: var(--muted); }
  .steps [data-state='ok'] .mark { color: var(--ok); }
  .steps [data-state='fail'] .mark { color: var(--danger); }
  .steps [data-state='wait'] .mark { color: var(--warn); }
  .steps [data-state='run'] .mark { color: var(--accent-text); }
  .panel { grid-column: 2; grid-row: 1 / span 2; display: flex; flex-direction: column; min-height: 0; min-width: 0; border-left: 1px solid var(--line); background: var(--sand); }
  header { display: flex; align-items: center; justify-content: space-between; padding: 10px 10px 6px 16px; }
  header strong { font: 600 15px var(--title); }
  .body { flex: 1; overflow-y: auto; overflow-x: hidden; padding: 0 16px 16px; }
  section { padding: 10px 0; border-bottom: 1px solid var(--line); }
  section:last-child { border-bottom: 0; }
  h2 { margin: 0 0 6px; font-size: 12px; font-weight: 600; color: var(--faint); }
  p { margin: 0; }
  .st { display: flex; align-items: center; gap: 8px; font-size: 14px; }
  .st.run { color: var(--accent-text); }
  .st.wait { color: var(--accent-text); }
  .st.fail { color: var(--danger); }
  .st.idle { color: var(--muted); }
  .sub { margin-top: 4px; font-size: 13px; color: var(--muted); }
  .none { font-size: 13px; color: var(--faint); }
  .list { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: minmax(0, 1fr); gap: 2px; }
  .list a, .lnk { display: flex; align-items: center; gap: 6px; width: 100%; min-width: 0; padding: 5px 6px; border: 0; border-radius: 8px; background: none; color: var(--ink); text-decoration: none; font-size: 13px; text-align: left; cursor: pointer; }
  .list a:hover, .lnk:hover { background: var(--sand-2); }
  .list a :global(svg) { flex: none; color: var(--faint); }
  .host { flex: none; max-width: 55%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 550; }
  .path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--muted); }
  .size { flex: none; font-size: 12px; color: var(--faint); }
  .tag { flex: none; font-size: 11px; padding: 1px 6px; border-radius: 6px; background: var(--ok-soft); color: var(--ok); }
  .lnk { color: var(--accent-text); font-weight: 550; }
  .credit { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--ink); font-variant-numeric: tabular-nums; }
  .gauge { width: 60px; height: 6px; border-radius: 3px; background: var(--sand-2); overflow: hidden; box-shadow: inset 0 0 0 1px var(--line); flex: none; }
  .gauge span { display: block; height: 100%; background: var(--accent); }
  .credit.low { color: var(--warn); }
  .credit.low .gauge span { background: var(--warn); }
  .seg { display: flex; padding: 3px; gap: 3px; border-radius: 10px; background: var(--sand-2); }
  .seg button { flex: 1; min-width: 0; height: 30px; border: 0; border-radius: 8px; background: transparent; color: var(--muted); font-size: 13px; cursor: pointer; }
  .seg button:hover { color: var(--ink); }
  .seg button.on { background: var(--surface); color: var(--ink); font-weight: 600; box-shadow: var(--shadow); }
  .spin { width: 12px; height: 12px; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: spin .8s linear infinite; flex: none; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
  .scrim { display: none; }

  /* A phone: a drawer from the right, over the chat. */
  @media (max-width: 860px) {
    .panel { position: fixed; inset: 0 0 0 auto; width: min(320px, 88vw); z-index: 30; border-left: 1px solid var(--line); border-left: 1px solid var(--wg-line-2); padding-bottom: env(safe-area-inset-bottom); }
    .scrim { display: block; position: fixed; inset: 0; z-index: 25; border: 0; background: rgba(20, 23, 29, .6); }
  }
</style>
