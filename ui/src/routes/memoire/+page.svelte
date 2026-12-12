<script>
  // What the assistant keeps (docs/MEMORY.md §7, lot 4): the member's own
  // memory and the team's, each file, its history (with the conversation
  // that wrote it), undo, and the members' proposals for the team's. Also
  // the « Configuration » view of BACKGROUND.md §5. No editor (M11): to
  // change it, ask the assistant, or the code workspace / GitHub.
  // Memory content may come from a web page the assistant read: Markdown
  // goes through md.js (raw HTML as text, safe links, DOMPurify), the rest
  // is text, never {@html}.
  import { untrack } from 'svelte'
  import { page } from '$app/state'
  import { base } from '#lib/base.js'
  import { api, size } from '#lib/api.js'
  import Icon from '#lib/Icon.svelte'
  import Markdown from '#lib/Markdown.svelte'

  const scope = $derived(page.url.searchParams.get('scope') === 'team' ? 'team' : 'me')
  const sel = $derived(page.url.searchParams.get('path') || '')

  let data = $state(null)
  let file = $state(null)
  let entries = $state([])
  let props = $state(null)
  let error = $state('')
  let fileError = $state('')
  let busy = $state(false)
  let notice = $state('')
  // The latest request wins (tabs and files change fast).
  let seq = 0

  const href = (s, p) => `${base}/memoire?scope=${s}${p ? `&path=${encodeURIComponent(p)}` : ''}`
  const SETTINGS = 'assistant/assistant.toml'
  const PERMISSIONS = 'assistant/permissions.toml'
  const isCommon = (p) => p.startsWith('common/')

  async function loadFiles(s) {
    const n = ++seq
    error = ''
    try {
      const d = await api.memoryFiles(s)
      if (n === seq) data = d
    } catch (e) { if (n === seq) { data = null; error = e.message } }
    if (s === 'team') loadProposals()
    else props = null
    loadPassed(s, n)
  }

  // Memory as cards (docs/MEMORY.md §12.5, Q4): a member's own memory that
  // passed in cards by itself says so here, with « Annuler » (the full
  // page in cards comes later). 404 without cards: nothing to say.
  let passed = $state(null)
  const SEEN = 'wgd-fiches-vu'
  async function loadPassed(s, n) {
    if (s !== 'me') { passed = null; return }
    try {
      const c = await api.memoryCards('me')
      let seen = ''
      try { seen = localStorage.getItem(SEEN) || '' } catch {}
      if (n === seq) passed = c.in_cards && c.migration?.auto && !c.migration.undone && c.migration.commit !== seen ? c.migration : null
    } catch { if (n === seq) passed = null }
  }

  function dismiss() {
    try { localStorage.setItem(SEEN, passed.commit) } catch {}
    passed = null
  }

  async function unmigrate() {
    if (!confirm('Remettre votre mémoire en fichiers, comme avant ? Elle ne repassera pas en fiches toute seule.')) return
    busy = true
    error = ''
    notice = ''
    try {
      await api.memoryUnmigrate('me')
      notice = 'Votre mémoire est revenue aux fichiers, comme avant. Elle ne repassera pas en fiches toute seule.'
      passed = null
      await loadFiles(scope)
      await loadSel(scope, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  async function loadProposals() {
    try { props = await api.proposals() } catch (e) { props = { error: e.message, proposals: [] } }
  }

  let fseq = 0
  async function loadSel(s, p) {
    const n = ++fseq
    fileError = ''
    file = null
    entries = []
    try {
      if (p && p !== PERMISSIONS) {
        const f = await api.memoryFile(s, p)
        if (n === fseq) file = f
      }
    } catch (e) { if (n === fseq) fileError = e.message }
    if (p && isCommon(p)) return
    try {
      const l = await api.memoryLog(s, p)
      if (n === fseq) entries = l
    } catch (e) { if (n === fseq) fileError ||= e.message }
  }

  $effect(() => { const s = scope; untrack(() => loadFiles(s)) })
  $effect(() => { const s = scope, p = sel; untrack(() => loadSel(s, p)) })

  // The files, grouped as people think of them.
  function group(p, s) {
    if (p === SETTINGS || p === PERMISSIONS) return 'Réglages'
    if (p === 'context.md' || p === 'assistant/context.md') return 'Contexte'
    const notes = s === 'me' ? 'notes/' : 'assistant/notes/'
    if (p.startsWith(notes) && p.endsWith('.md') && p.split('/').at(-1).toLowerCase() !== 'readme.md') return 'Notes'
    if (p.startsWith('skills/')) return 'Skills'
    return 'Autres'
  }
  const GROUPS = ['Réglages', 'Contexte', 'Notes', 'Skills', 'Skills communs (wagudesk)', 'Autres']
  const groups = $derived.by(() => {
    if (!data) return []
    const g = Object.fromEntries(GROUPS.map((n) => [n, []]))
    for (const f of data.files) g[group(f.path, scope)].push(f)
    for (const c of data.settings?.common ?? []) g['Skills communs (wagudesk)'].push({ path: c.path, label: c.name, title: c.description })
    return GROUPS.map((n) => [n, g[n].sort((a, b) => a.path.localeCompare(b.path))]).filter(([, l]) => l.length)
  })

  const settings = $derived(data?.settings ?? null)
  const md = $derived(file && /\.(md|markdown)$/i.test(file.path))

  async function undo(e) {
    const what = scope === 'me' ? 'Oublier' : 'Annuler'
    if (!confirm(`${what} « ${e.subject} » (${e.date}) ? Un nouveau changement le défait ; l'historique le garde.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      await api.memoryRevert(scope, e.commit)
      notice = scope === 'me' ? 'Oublié : l\'assistant ne le saura plus à partir du prochain message.' : 'Annulé dans la mémoire de l\'équipe.'
      await loadFiles(scope)
      await loadSel(scope, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  async function decide(p, accept) {
    const what = p.card ? `la fiche « ${p.card} » proposée par ${p.login}` : `la proposition de ${p.login}`
    if (!confirm(accept ? `Accepter ${what} ? Elle entre dans la mémoire de l'équipe.` : `Refuser ${what} ? Elle est abandonnée.`)) return
    busy = true
    error = ''
    notice = ''
    try {
      notice = (await api.decide(p.login, accept, p.head, p.card)).message
      await loadFiles(scope)
      await loadSel(scope, sel)
    } catch (err) { error = err.message } finally { busy = false }
  }

  const STATUS = { A: 'ajouté', M: 'modifié', D: 'supprimé' }
  // A unified diff as people read it: per file, its lines added, removed
  // or kept (around a change); git's headers left out. A line both removed
  // and added in the same block (an end of line, a move) counts as kept.
  function diffFiles(d) {
    const files = []
    let file = null, hunk = []
    const flush = () => {
      if (!file || !hunk.length) { hunk = []; return }
      const norm = (t) => t.replace(/\r$/, '').trimEnd()
      const added = new Set(hunk.filter((l) => l.k === 'add').map((l) => norm(l.t)))
      const removed = new Set(hunk.filter((l) => l.k === 'del').map((l) => norm(l.t)))
      const seen = new Set()
      for (const l of hunk) {
        const same = (l.k === 'add' && removed.has(norm(l.t))) || (l.k === 'del' && added.has(norm(l.t)))
        if (same) { if (l.k === 'add' || seen.has(norm(l.t))) continue; seen.add(norm(l.t)); file.lines.push({ k: 'ctx', t: l.t }); continue }
        file.lines.push(l)
      }
      if (file.lines.length && file.lines.at(-1).k !== 'gap') file.lines.push({ k: 'gap' })
      hunk = []
    }
    for (const raw of (d || '').split('\n')) {
      if (raw.startsWith('diff --git') || raw.startsWith('index ') || raw.startsWith('new file') || raw.startsWith('deleted file')) continue
      if (raw.startsWith('--- ')) { flush(); continue }
      if (raw.startsWith('+++ ')) { file = { path: raw.slice(4).replace(/^b\//, ''), lines: [] }; files.push(file); continue }
      if (raw.startsWith('@@')) { flush(); continue }
      if (!file) continue
      if (raw.startsWith('+')) hunk.push({ k: 'add', t: raw.slice(1) })
      else if (raw.startsWith('-')) hunk.push({ k: 'del', t: raw.slice(1) })
      else if (raw.startsWith(' ')) hunk.push({ k: 'ctx', t: raw.slice(1) })
    }
    flush()
    for (const f of files) if (f.lines.at(-1)?.k === 'gap') f.lines.pop()
    return files.filter((f) => f.lines.some((l) => l.k === 'add' || l.k === 'del'))
  }
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="brain" size={22} /> Mémoire</h1>
    <p class="lead">
      Ce que l'assistant retient de vous et de l'équipe, et d'où ça vient. Pour changer quelque chose, demandez-le à l'assistant ;
      pour l'équipe, aussi depuis l'espace de code ou GitHub. Ici, on relit, on annule et on tranche les propositions : pas d'éditeur.
    </p>

    <div class="tabs" role="tablist">
      <a role="tab" aria-selected={scope === 'me'} class:on={scope === 'me'} href={href('me')}>Ma mémoire</a>
      <a role="tab" aria-selected={scope === 'team'} class:on={scope === 'team'} href={href('team')}>Équipe</a>
    </div>

    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if notice}<div class="done"><Icon name="check" size={15} /> {notice}</div>{/if}
    {#if scope === 'me' && passed}
      <div class="passed" role="status">
        <Icon name="brain" size={16} />
        <p><strong>Votre mémoire est passée en fiches.</strong> Ce que l'assistant retenait de vous (context.md, notes) est rangé en fiches, une par chose retenue ; le texte n'a pas changé.</p>
        <div class="pact">
          <button class="btn ghost sm" disabled={busy} onclick={unmigrate}>Annuler</button>
          <button class="btn ghost sm" onclick={dismiss}>Fermer</button>
        </div>
      </div>
    {/if}

    {#if scope === 'team' && props}
      <section class="props">
        <h2>Propositions</h2>
        {#if props.error}
          <p class="muted">{props.error}</p>
        {:else if !props.proposals.length}
          <p class="muted">Aucune proposition en attente.{props.can_decide ? '' : ' Ce que vous demandez à l\'assistant de retenir pour l\'équipe devient une proposition qu\'un admin accepte.'}</p>
        {/if}
        {#each props.proposals ?? [] as p (p.branch)}
          <div class="prop">
            <div class="phead"><strong>{p.mine ? 'Votre proposition' : `Proposition de ${p.login}`}</strong>{#if p.card} <span class="tag">fiche <code>{p.card}</code></span>{/if}
              {#if !props.can_decide}<span class="tag">Votre proposition attend un admin</span>{/if}
            </div>
            <ul class="pfiles">
              {#each p.files as f}<li><span class="st st-{f.status}">{STATUS[f.status] ?? f.status}</span> <code>{f.path}</code></li>{/each}
            </ul>
            {#if p.log.length}<ul class="plog">{#each p.log as l}<li>{l.subject}</li>{/each}</ul>{/if}
            {#if p.diff}
              <div class="diff">
                <p class="legend"><span class="k add">Ajouté</span> <span class="k del">Retiré</span> <span class="k ctx">Inchangé, autour</span></p>
                {#each diffFiles(p.diff) as f (f.path)}
                  <div class="dfile"><div class="dpath">{f.path}</div>
                    {#each f.lines as l, i (i)}
                      {#if l.k === 'gap'}<div class="dl gap" aria-hidden="true">…</div>
                      {:else}<div class="dl {l.k}"><span class="sign" aria-label={l.k === 'add' ? 'ajouté' : l.k === 'del' ? 'retiré' : 'inchangé'}>{l.k === 'add' ? '+' : l.k === 'del' ? '−' : ''}</span><span class="dt">{l.t || ' '}</span></div>{/if}
                    {/each}
                  </div>
                {:else}
                  <pre class="raw">{p.diff}</pre>
                {/each}
              </div>
            {/if}
            {#if props.can_decide}
              <div class="pact">
                <button class="btn" disabled={busy} onclick={() => decide(p, true)}><Icon name="check" size={15} /> Accepter</button>
                <button class="btn danger" disabled={busy} onclick={() => decide(p, false)}><Icon name="x" size={15} /> Refuser</button>
              </div>
            {/if}
          </div>
        {/each}
      </section>
    {/if}

    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      <div class="panes">
        <nav class="files" aria-label="Fichiers">
          <a class="all" class:on={!sel} href={href(scope)}><Icon name="reset" size={15} /> Tous les changements</a>
          {#each groups as [label, list]}
            <div class="group">{label}</div>
            {#each list as f (f.path)}
              <a class:on={sel === f.path} href={href(scope, f.path)} title={f.title ?? f.path}>
                <span class="fname">{f.label ?? f.path}</span>{#if f.size != null}<span class="fsize">{size(f.size)}</span>{/if}
              </a>
            {/each}
          {:else}
            <p class="muted">{scope === 'me' ? 'Rien encore : l\'assistant y range ce qu\'il retient de vous.' : 'Rien encore dans la mémoire de l\'équipe.'}</p>
          {/each}
        </nav>

        <div class="view">
          <h2 class="path">{sel || 'Tous les changements'}</h2>
          {#if fileError}<div class="fail"><Icon name="alert" size={15} /> {fileError}</div>{/if}
          {#if sel === PERMISSIONS}
            <p class="box">Ce qui demande une confirmation dans la conversation. Les confirmations se règlent sur la page <a href="{base}/confirmations">Confirmations</a> (un admin les change).</p>
          {:else if file}
            {#if sel === SETTINGS && settings}
              <dl class="box">
                <dt>Nom</dt><dd>{settings.name || '(par défaut)'}</dd>
                <dt>Ton de la marque</dt><dd>{settings.brand_tone || '(par défaut : professionnel et chaleureux)'}</dd>
                <dt>Idées d'amélioration</dt><dd>{settings.improvements ? 'activées' : 'désactivées'}</dd>
              </dl>
            {/if}
            {#if md}
              <div class="content"><Markdown text={file.content} /></div>
            {:else}
              <pre class="content raw">{file.content}</pre>
            {/if}
          {/if}

          {#if sel && isCommon(sel)}
            <p class="muted small">Skill commun à toutes les équipes, livré avec wagudesk : en lecture seule, sans historique ici.</p>
          {:else}
            <h3>Historique</h3>
            <ol class="log">
              {#each entries as e (e.commit)}
                <li class:undone={e.undone}>
                  <div class="line"><span class="date">{e.date}</span> · <span class="author">{e.author}</span> · <span class="subj">{e.subject}</span></div>
                  <div class="meta">
                    <code title={e.commit}>{e.short}</code>
                    {#if e.thread}<a href="{base}/t/{e.thread}">conversation</a>{:else if e.other_thread}<span class="tag">depuis la conversation d'un membre</span>{/if}
                    {#if e.task}<span class="tag">tâche de fond</span>{/if}
                    {#if e.undone}<span class="tag">annulé</span>{/if}
                    {#if data.can_undo && !e.undone && !e.reverts}
                      <button class="btn ghost sm" disabled={busy} onclick={() => undo(e)}>{scope === 'me' ? 'Oublier' : 'Annuler ce changement'}</button>
                    {/if}
                  </div>
                </li>
              {:else}
                <li class="none">Aucun changement.</li>
              {/each}
            </ol>
          {/if}
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 980px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 8px; }
  h3 { font: 600 14px var(--title); margin: 18px 0 8px; color: var(--muted); }
  .lead { color: var(--muted); margin: 0 0 18px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .small { font-size: 12.5px; margin-top: 12px; }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); margin-bottom: 16px; }
  .tabs a { padding: 8px 14px; color: var(--muted); text-decoration: none; font-size: 14px; border-bottom: 2px solid transparent; margin-bottom: -1px; }
  .tabs a.on { color: var(--accent-text); border-bottom-color: var(--accent); font-weight: 550; }
  .fail, .done { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; font-size: 14px; margin-bottom: 14px; }
  .fail { background: var(--danger-soft); color: var(--danger); }
  .done { background: var(--ok-soft); color: var(--ok); }
  .passed { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 12px; background: var(--accent-soft); color: var(--ink); font-size: 14px; margin-bottom: 14px; }
  .passed p { flex: 1; min-width: 220px; margin: 0; }
  .passed .pact { margin: 0; }
  .passed .btn.sm { margin-left: 0; }
  .panes { display: grid; grid-template-columns: 260px minmax(0, 1fr); gap: 18px; align-items: start; }
  .files { display: flex; flex-direction: column; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 6px; }
  .files a { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 8px; color: var(--ink); text-decoration: none; font-size: 13px; }
  .files a:hover { background: var(--sand-2); }
  .files a.on { background: var(--accent-soft); color: var(--accent-text); }
  .files .all { font-weight: 550; }
  .fname { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .fsize { color: var(--faint); font-size: 11.5px; flex: none; }
  .group { font-size: 10.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .09em; color: var(--faint); padding: 12px 8px 4px; }
  .view { min-width: 0; }
  .path { font: 600 15px var(--mono); overflow-wrap: anywhere; }
  .box { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; font-size: 14px; margin: 0 0 12px; }
  dl.box { display: grid; grid-template-columns: max-content 1fr; gap: 6px 14px; }
  dt { color: var(--faint); }
  dd { margin: 0; }
  .content { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 4px 16px; font-size: 14px; overflow-wrap: anywhere; }
  .raw { padding: 12px 14px; font: 12.5px/1.5 var(--mono); white-space: pre-wrap; margin: 0; }
  .log { list-style: none; padding: 0; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  .log li { padding: 9px 12px; border-top: 1px solid var(--line); font-size: 13.5px; }
  .log li:first-child { border-top: 0; }
  .log li.undone .subj { text-decoration: line-through; color: var(--faint); }
  .log li.none { color: var(--faint); }
  .date { color: var(--muted); font-variant-numeric: tabular-nums; }
  .author { font-weight: 550; }
  .meta { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; margin-top: 4px; font-size: 12.5px; }
  .meta code { font: 12px var(--mono); color: var(--faint); }
  .meta a { color: var(--accent-text); }
  .tag { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 6px; }
  .btn.sm { height: 28px; padding: 0 10px; font-size: 12.5px; margin-left: auto; }
  .props { margin-bottom: 22px; }
  .prop { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); padding: 12px 14px; margin-bottom: 10px; font-size: 14px; }
  .phead { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .pfiles, .plog { list-style: none; padding: 0; margin: 8px 0 0; }
  .pfiles code { font: 12.5px var(--mono); overflow-wrap: anywhere; }
  .plog li { color: var(--muted); font-size: 13px; }
  .plog li::before { content: '· '; }
  .st { font-size: 12px; border-radius: 6px; padding: 1px 6px; background: var(--sand); color: var(--muted); }
  .st-A { background: var(--ok-soft); color: var(--ok); }
  .st-D { background: var(--danger-soft); color: var(--danger); }
  .diff { margin: 10px 0 0; display: grid; gap: 10px; max-height: 480px; overflow: auto; }
  .legend { margin: 0; display: flex; gap: 8px; flex-wrap: wrap; font-size: 12px; }
  .k { padding: 1px 8px; border-radius: 6px; }
  .k.add, .dl.add { background: var(--ok-soft); color: var(--ok); }
  .k.del, .dl.del { background: var(--danger-soft); color: var(--danger); }
  .k.ctx { background: var(--sand); color: var(--muted); }
  .dfile { border: 1px solid var(--line); border-radius: 10px; overflow: hidden; }
  .dpath { padding: 6px 10px; font: 12px var(--mono); color: var(--muted); border-bottom: 1px solid var(--line); background: var(--surface); }
  .dl { display: grid; grid-template-columns: 22px 1fr; font-size: 14px; line-height: 1.5; }
  .dl.ctx { color: var(--muted); }
  .dl.gap { display: block; padding: 0 10px; color: var(--faint); }
  .sign { text-align: center; font-weight: 700; }
  .dt { padding-right: 10px; white-space: pre-wrap; overflow-wrap: anywhere; min-width: 0; }
  .raw { margin: 0; font: 12px/1.5 var(--mono); white-space: pre-wrap; }
  .pact { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
  @media (max-width: 860px) {
    .panes { grid-template-columns: 1fr; }
    .col { padding: 18px 12px 32px; }
  }
</style>
