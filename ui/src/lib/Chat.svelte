<script module>
  // A first message written on the new-conversation screen: sent by the
  // thread's page once it listens (so nothing of the answer is missed).
  let outbox = null
</script>

<script>
  import { onDestroy, onMount, tick, untrack } from 'svelte'
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { api, listen, size } from './api.js'
  import { app, refreshThreads, refreshCredit, touchThread } from './state.svelte.js'
  import { prefs, setPref, narrow } from './prefs.svelte.js'
  import { toolLabel, isNote, remembered, suggestionId, pullRequest, releaseOf, isBrowser, procedureId } from './tools.js'
  import PullRequest from './PullRequest.svelte'
  import ReleaseRun from './ReleaseRun.svelte'
  import BrowserCard from './BrowserCard.svelte'
  import Markdown from './Markdown.svelte'
  import Tool from './Tool.svelte'
  import Improvement from './Improvement.svelte'
  import Remembered from './Remembered.svelte'
  import SkillSuggestion from './SkillSuggestion.svelte'
  import SubGroup from './SubGroup.svelte'
  import Opening from './Opening.svelte'
  import Procedure from './Procedure.svelte'
  import PanicDot from './PanicDot.svelte'
  import Composer from './Composer.svelte'
  import Panel from './Panel.svelte'
  import Icon from './Icon.svelte'

  /** focus: a message's id to show (opened from the search, ?m=…).
   *  draft: what the phone shared to WaguDesk (device.js), in the input of a
   *  new conversation, not sent: {text, files}, or {lost: true}. */
  let { id = null, focus = null, draft = null } = $props()
  // The assistant's avatar: its initial on the accent gradient.
  const initial = $derived((app.me?.assistant || 'Wagu').trim().charAt(0).toUpperCase())

  let messages = $state([])
  // Sent while the assistant works: shown apart until its next step reads them.
  let queued = $state([])
  // The thread's files (side panel).
  let files = $state([])
  // Compact mode: the runs of actions opened by a click.
  let unfolded = $state({})
  let gates = $state([])
  let partial = $state(null)
  let running = $state(false)
  let failure = $state('')
  // A message that did not go: back in the composer (its draft), not lost.
  let back = $state(null)
  // Another conversation: nothing given back from the previous one.
  $effect(() => { id; untrack(() => { back = null }) })
  const unsent = (e) => e.status === 0 ? 'Pas de réseau : le message n\'est pas parti. Il est resté dans le champ : envoyez-le au retour du réseau.' : e.message
  let loading = $state(true)
  let missing = $state(false)
  /** A team task's run as another member, opened by an admin: its owner (read only). */
  let readonly = $state(null)
  // A shared conversation (docs/BACKLOG.md 09): how I may open it (owner,
  // write, read, team), its owner, who is in it, whom its gates wait for,
  // whose run is going; the names of the people.
  let access = $state('owner')
  let threadOwner = $state(null)
  let shares = $state([])
  let names = $state({})
  let gatesFor = $state(null)
  let actor = $state(null)
  const me = $derived(app.me?.login ?? null)
  // Shared now, or once: someone else wrote in it (her invitation since
  // removed, or she left): who wrote what stays shown.
  const shared = $derived(access === 'write' || access === 'read' || shares.length > 0 || messages.some((m) => m.author && threadOwner && m.author !== threadOwner))
  const nameOf = (l) => (l === me ? 'Vous' : names[l] ?? l)
  // The gates wait for someone else: not mine to answer.
  const othersGates = $derived(gatesFor && gatesFor !== me ? gatesFor : null)
  const canAnswer = $derived(!readonly && access !== 'read' && !othersGates)
  /** What kind of thread (chat, scheduled, sub, background) and where it comes from (api.rs origin). */
  let kind = $state('chat')
  let origin = $state(null)
  /** How its last run ended (threads.status: done, failed, waiting, interrupted…). */
  let status = $state(null)
  // The thread's first message: in a thread the machine started, what the model was told (Opening.svelte).
  const firstUser = $derived(messages.find((m) => m.role === 'user')?.id ?? null)
  // A task's thread that ended (audit 2C): its report first (the final
  // answer, how many actions), the run itself folded. Only while nobody
  // wrote in it but its opening, and only a run that ended well: one that
  // waits for a confirmation, failed or was interrupted shows its steps.
  const report = $derived.by(() => {
    if (kind === 'chat' || kind === 'procedure' || running || status !== 'done' || gates.length) return null
    if (messages.filter((m) => m.role === 'user' && m.parts.some((p) => p.type === 'text')).length !== 1) return null
    const last = [...messages].reverse().find((m) => m.role === 'assistant' && m.parts.some((p) => p.type === 'text' && p.text.trim()))
    if (!last) return null
    const calls = messages.flatMap((m) => m.parts).filter((p) => p.type === 'tool_call')
    // A skill suggested by the run stays in view under the report (its card, not folded in the steps).
    const suggested = calls.map((c) => ({ call: c, result: view.results.get(c.id), id: suggestionId(c, view.results.get(c.id)) })).filter((x) => x.id)
    return { text: last.parts.filter((p) => p.type === 'text').map((p) => p.text).join('\n\n'), steps: calls.length, failed: calls.filter((c) => view.results.get(c.id)?.ok === false).length, suggested }
  })
  let showSteps = $state(false)
  let scroller = $state()
  let atBottom = $state(true)
  let stop = null
  let closed = false

  // ---------- the thread and its events ----------
  async function load() {
    try {
      const t = await api.thread(id)
      messages = t.messages
      access = t.access ?? 'owner'
      readonly = access === 'team' ? t.owner : null
      threadOwner = t.thread_owner ?? null
      shares = t.shares ?? []
      names = t.names ?? {}
      gatesFor = t.gates_for ?? null
      actor = t.actor ?? null
      origin = t.origin ?? null
      kind = t.thread?.kind ?? 'chat'
      status = t.thread?.status ?? null
      app.view = { id, title: t.thread?.title ?? null, kind, origin, readonly, access }
      queued = t.queued ?? []
      gates = t.gates ?? []
      partial = t.partial
      running = t.running
      loading = false
      refreshFiles()
      await tick()
      // Opened at a message (the search): that one in view instead.
      if (!focus) toBottom(true)
    } catch (e) {
      loading = false
      if (e.status === 404) missing = true
      else failure = e.message
    }
  }

  function open() {
    stop?.()
    let opened = false
    stop = listen(id, on, () => {
      if (closed) return
      // Lost: read the thread again, then listen again.
      setTimeout(async () => { if (!closed) { await load(); open() } }, opened ? 1000 : 3000)
    })
    opened = true
  }

  function merge(target, parts) {
    for (const p of parts) {
      const last = target.at(-1)
      if ((p.type === 'text' || p.type === 'thinking') && last?.type === p.type) last.text += p.text
      else target.push({ ...p })
    }
  }

  function on(name, d) {
    if (name === 'run') {
      running = d.status === 'running'
      status = d.status
      if (d.status === 'running') { failure = ''; return }
      partial = null
      if (d.status === 'failed') failure = d.error || 'La réponse a échoué.'
      // Whose gates they are, and who ran: from the thread as the server says.
      if (d.status === 'waiting') { gates = d.gates ?? []; if (shared) load() }
      refreshThreads()
      refreshCredit()
      refreshFiles()
    } else if (name === 'delta') {
      if (!partial || partial.id !== d.message_id) partial = { id: d.message_id, role: 'assistant', parts: [] }
      merge(partial.parts, d.parts)
      follow()
    } else if (name === 'partial') {
      partial = d
    } else if (name === 'message') {
      place(d)
      if (partial?.id === d.id || d.role === 'assistant') partial = null
      for (const p of d.parts) if (p.type === 'gate' && p.answer === null && !gates.some((g) => g.id === p.id)) gates.push(p)
      follow()
    } else if (name === 'gate') {
      gates = gates.filter((g) => g.id !== d.id)
      for (const m of messages) for (const p of m.parts) if (p.type === 'gate' && p.id === d.id) p.answer = d.answer
    }
  }

  // A user message where it belongs: queued (for the run's next step) or
  // in the thread, in place if already shown.
  function place(d) {
    const q = queued.findIndex((m) => m.id === d.id)
    if (d.queued) {
      if (q >= 0) queued[q] = d
      else { messages = messages.filter((m) => m.id !== d.id); queued.push(d) }
      return
    }
    if (q >= 0) queued.splice(q, 1)
    const i = messages.findIndex((m) => m.id === d.id)
    if (i >= 0) messages[i] = d
    else messages.push(d)
  }

  async function refreshFiles() {
    if (!id || !app.me?.files) return
    try { files = await api.files(id) } catch {}
  }

  // ---------- writing ----------
  async function send({ id: mid, text, images, files = [] }) {
    failure = ''
    if (!id) {
      const tid = crypto.randomUUID()
      try { await api.create(tid) } catch (e) { failure = unsent(e); back = { text, images, files: files.map((f) => f.file) }; return }
      back = null
      outbox = { id: tid, text, images, files }
      touchThread(tid, text.slice(0, 80) || (images.length ? 'Image' : `Fichier : ${files[0]?.name ?? ''}`))
      goto(`${base}/t/${tid}`)
      return
    }
    await post(text, images, files, mid)
  }

  // While a run goes, the message is sent now and read at its next step.
  async function post(text, images, attached = [], again = null) {
    const mid = again ?? crypto.randomUUID()
    const parts = []
    images.forEach((img, n) => parts.push({ type: 'image', mime: img.mime, n, url: img.url }))
    if (text) parts.push({ type: 'text', text })
    attached.forEach((f) => parts.push({ type: 'file', name: f.name, mime: f.mime, size: f.size }))
    const now = running
    place({ id: mid, role: 'user', created: Date.now() / 1000, parts, sending: true, queued: now, author: me })
    if (!now) {
      // Writing instead of answering: the open gates are refused.
      for (const g of gates) for (const m of messages) for (const p of m.parts) if (p.type === 'gate' && p.id === g.id) p.answer = 'deny'
      gates = []
      running = true
    }
    touchThread(id, text.slice(0, 80))
    await tick()
    toBottom(true)
    try {
      const refs = []
      for (const f of attached) refs.push(await api.upload(id, f.file))
      const r = await api.send(id, { id: mid, text, images: images.map(({ mime, data, name }) => ({ mime, data, name })), files: refs.map(({ id, name, mime }) => ({ id, name, mime })) })
      // Sent: nothing left to give back (a composer drawn again stays empty).
      back = null
      const m = [...messages, ...queued].find((x) => x.id === mid)
      if (m) m.sending = false
      if (m && r?.queued && !queued.some((x) => x.id === mid)) place({ ...m, queued: true })
      if (attached.length) refreshFiles()
    } catch (e) {
      if (!now) running = false
      failure = e.status === 409 && !shared ? 'Une réponse est déjà en cours.' : unsent(e)
      messages = messages.filter((m) => m.id !== mid)
      queued = queued.filter((m) => m.id !== mid)
      // Given back in the field (no network, or refused): sent again as is,
      // with the same id (the agent drops a copy it already has, api.rs send).
      back = { text, images, files: attached.map((f) => f.file), id: mid }
    }
  }

  async function answer(call, allow) {
    try {
      await api.answer(id, call, allow)
      running = true
      on('gate', { id: call, answer: allow ? 'allow' : 'deny' })
    } catch (e) {
      failure = e.message
      await load()
    }
  }

  async function cancel() {
    try { await api.cancel(id) } catch {}
  }

  // ---------- scrolling ----------
  function onscroll() {
    if (!scroller) return
    atBottom = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80
  }
  function toBottom(force = false) {
    if (scroller && (force || atBottom)) scroller.scrollTop = scroller.scrollHeight
  }
  function follow() {
    if (atBottom) tick().then(() => toBottom())
  }

  // A message found by the search (?m=…): its turn centred and marked a
  // moment, the run's steps unfolded if a task's report hid it. Again when
  // another message of this thread is opened, not on each streamed word.
  let found = $state(null)
  $effect(() => {
    const want = focus
    if (!want || loading) return
    untrack(async () => {
      const t = view.turns.find((x) => (x.role === 'user' ? x.m.id === want : x.parts.some((p) => p.mid === want)))
      if (!t) return
      if (t.role === 'assistant' && report) showSteps = true
      await tick()
      const el = scroller?.querySelector(`[data-turn="${CSS.escape(t.key)}"]`)
      if (!el) return
      el.scrollIntoView({ block: 'center' })
      found = t.key
      setTimeout(() => { if (found === t.key) found = null }, 2600)
    })
  })

  // ---------- what is shown ----------
  // Tool results and gates are shown with their call; a user message made
  // only of tool results is not shown; the assistant's messages in a row
  // make one turn.
  const view = $derived.by(() => {
    const results = new Map(), gateOf = new Map(), calls = new Set()
    const all = partial ? [...messages, partial] : messages
    for (const m of all) for (const p of m.parts) {
      if (p.type === 'tool_result') results.set(p.id, p)
      else if (p.type === 'gate') gateOf.set(p.id, p)
      else if (p.type === 'tool_call') calls.add(p.id)
    }
    const turns = []
    for (const m of all) {
      if (m.role === 'user') {
        if (m.parts.every((p) => p.type === 'tool_result')) continue
        turns.push({ role: 'user', key: m.id, m })
        continue
      }
      const parts = m.parts
        .filter((p) => p.type !== 'gate' || !calls.has(p.id))
        .map((p) => ({ ...p, mid: m.id, streaming: m === partial, author: m.author ?? (m === partial ? actor : null) }))
      const last = turns.at(-1)
      if (last?.role === 'assistant') last.parts.push(...parts)
      else turns.push({ role: 'assistant', key: m.id, parts })
    }
    // Sub-agents (SubGroup.svelte): an answer's task_start calls in one card
    // at the first of them; its other task_* calls fold into it.
    const subGroups = new Map(), subHidden = new Set()
    const task = (p, w) => p.type === 'tool_call' && new RegExp(`(^|__)task_(${w})$`).test(p.name ?? '')
    for (const t of turns) {
      if (t.role !== 'assistant') continue
      const starts = t.parts.filter((p) => task(p, 'start'))
      if (!starts.length) continue
      subGroups.set(starts[0].id, starts.map((c) => ({ call: c, result: results.get(c.id) })))
      for (const p of t.parts) if ((task(p, 'start') && p.id !== starts[0].id) || (task(p, 'wait|status|cancel') && !gateOf.get(p.id))) subHidden.add(p.id)
    }
    return { turns, results, gateOf, subGroups, subHidden }
  })

  // The interactive browser (agent/src/browser.rs, docs/BACKLOG.md 12):
  // its card under the conversation's last browser call.
  const lastBrowser = $derived.by(() => {
    let last = null
    for (const t of view.turns) if (t.role === 'assistant') for (const p of t.parts) if (p.type === 'tool_call' && isBrowser(p.name)) last = p.id
    return last
  })

  // An assistant turn's parts as shown: one each, or in compact mode the
  // actions and reflections in a row folded into one line (a call waiting
  // for a yes and an improvement card stay out, in view).
  function blocks(parts) {
    const out = []
    parts.forEach((p, i) => {
      const key = p.mid + ':' + i
      if (p.type === 'tool_call' && view.subHidden.has(p.id)) return
      const folds = prefs.tools === 'compact' && (
        (p.type === 'tool_call' && !isNote(p.name) && !remembered(p, view.results.get(p.id)) && !suggestionId(p, view.results.get(p.id)) && !pullRequest(p, view.results.get(p.id)) && !releaseOf(p, view.results.get(p.id)) && p.id !== lastBrowser && !view.subGroups.has(p.id) && !(view.gateOf.get(p.id)?.answer === null && !view.results.get(p.id))) ||
        (p.type === 'thinking' && p.text.trim()))
      if (!folds) {
        // An empty text between two actions does not split them.
        if (!(prefs.tools === 'compact' && p.type === 'text' && !p.text.trim())) out.push({ key, p })
        return
      }
      const last = out.at(-1)
      if (last?.fold) last.items.push({ key, p })
      else out.push({ key: 'fold:' + key, fold: true, items: [{ key, p }] })
    })
    return out
  }

  function foldSummary(items) {
    const calls = items.filter((x) => x.p.type === 'tool_call').map((x) => x.p)
    const thoughts = items.length - calls.length
    const labels = [...new Set(calls.map((c) => toolLabel(c.name, c.args).label))]
    const res = calls.map((c) => view.results.get(c.id))
    const state = calls.some((c, i) => !res[i] && running) ? 'running' : res.some((r) => r && !r.ok) ? 'error' : 'ok'
    const count = [calls.length && `${calls.length} action${calls.length > 1 ? 's' : ''}`, thoughts && `${thoughts > 1 ? `${thoughts} réflexions` : 'réflexion'}`].filter(Boolean).join(' · ')
    return { count, labels: labels.join(', '), state }
  }

  const thinkingNow = $derived(running && !(partial?.parts ?? []).some((p) => p.type === 'text' && p.text.trim()))
  // What it is doing (a tool called, no result yet), said after 3 s of work.
  const stepNow = $derived.by(() => {
    if (!running) return null
    const calls = [...messages, ...(partial ? [partial] : [])].slice(-6).flatMap((m) => m.parts).filter((p) => p.type === 'tool_call' && !view.results.get(p.id))
    const c = calls.at(-1)
    return c ? toolLabel(c.name, c.args).label : 'Réflexion'
  })
  let longRun = $state(false)
  $effect(() => {
    if (!thinkingNow) { longRun = false; return }
    const t = setTimeout(() => (longRun = true), 3000)
    return () => clearTimeout(t)
  })
  const lastTurnIsUser = $derived(view.turns.at(-1)?.role !== 'assistant')
  const imgSrc = (m, p) => p.url ?? api.image(id, m.id, p.n)

  const SUGGESTIONS = [
    'Montre-moi les pages de mon site',
    'Qu\'est-ce que tu sais faire pour moi ?',
    'Aide-moi à écrire un mail à un client',
  ]

  // ---------- life ---------- (a new id: a new component, see t/[id])
  onMount(() => {
    // Another thread on a phone: the panel's drawer closes.
    if (narrow()) setPref('panel', false)
    if (!id) return
    load().then(() => {
      if (closed || missing) return
      open()
      if (outbox?.id === id) {
        const o = outbox
        outbox = null
        // The listener opens first: then the message goes.
        setTimeout(() => post(o.text, o.images, o.files), 150)
      }
    })
  })
  onDestroy(() => { closed = true; stop?.(); if (app.view?.id === id) app.view = null })
</script>

<div class="chat" class:with-panel={id && !missing && prefs.panel}>
  {#if missing}
    <div class="empty"><h1>Conversation introuvable</h1><p>Elle a peut-être été supprimée.</p><a class="btn" href="{base}/">Nouvelle conversation</a></div>
  {:else if !id}
    <div class="empty">
      <img src="{base}/brand/icon.svg" alt="" width="56" height="56" />
      <h1>Bonjour{app.me?.name ? ` ${app.me.name.split(' ')[0]}` : ''}, que fait-on aujourd'hui ?</h1>
      {#if !draft}
      <div class="sugg">
        {#each SUGGESTIONS as s}<button onclick={() => send({ text: s, images: [] })}>{s}</button>{/each}
      </div>
      {/if}
    </div>
    <div class="foot">
      {#if draft?.lost}<div class="shared lost" role="status"><Icon name="alert" size={15} /> Le partage n'a pas pu être lu. Partagez-le à nouveau depuis votre téléphone.</div>
      {:else if draft}<div class="shared" role="status"><Icon name="info" size={15} /> Reçu depuis votre téléphone. Rien n'est envoyé : relisez, retirez ce qui ne doit pas partir, puis envoyez.</div>{/if}
      <Composer images={app.me?.images} files={app.me?.files} fileMax={app.me?.file_max} voice={app.me?.voice} draft={back ?? (app.me && !draft?.lost ? draft : null)} onsend={send} autofocus />{#if failure}<div class="fail">{failure}</div>{/if}</div>
  {:else}
    <div class="scroll" bind:this={scroller} {onscroll}>
      <div class="col">
        {#if loading}<div class="loading"><PanicDot size={40} label="Chargement" /></div>{/if}
        {#each view.turns as turn (turn.key)}
          {#if turn.role === 'user'}
            {#if kind !== 'chat' && turn.m.id === firstUser}
              <Opening {kind} {origin} text={turn.m.parts.filter((p) => p.type === 'text').map((p) => p.text).join('\n')} />
              {#if kind === 'procedure'}<Procedure {id} tick={messages.length * 2 + (running ? 1 : 0)} />{/if}
              {#if report}{@render reportCard()}{/if}
            {:else}
              {@render user(turn.m)}
            {/if}
          {:else if report && !showSteps}
          {:else}
            <div class="assistant" data-turn={turn.key} class:found={found === turn.key}>
              <div class="avatar" aria-hidden="true">{initial}</div>
              <div class="body">
                {#each blocks(turn.parts) as b (b.key)}
                  {#if b.fold}
                    {@const s = foldSummary(b.items)}
                    <div class="fold" data-state={s.state}>
                      <button class="fold-row" aria-expanded={!!unfolded[b.key]} onclick={() => (unfolded[b.key] = !unfolded[b.key])}>
                        <span class="dot">{#if s.state === 'running'}<span class="spin"></span>{:else if s.state === 'error'}<Icon name="x" size={14} />{:else}<Icon name="layers" size={14} />{/if}</span>
                        <span class="count">{s.count}</span><span class="labels">{s.labels}</span>
                        <span class="chev" class:open={unfolded[b.key]}><Icon name="chevron" size={14} /></span>
                      </button>
                      {#if unfolded[b.key]}<div class="fold-items">{#each b.items as x (x.key)}{@render part(x.p)}{/each}</div>{/if}
                    </div>
                  {:else}
                    {@render part(b.p)}
                  {/if}
                {/each}
                {#if thinkingNow && view.turns.at(-1) === turn}<span class="working"><PanicDot />{#if longRun && stepNow}<span class="step">{stepNow}…</span>{/if}</span>{/if}
              </div>
            </div>
          {/if}
        {/each}
        <!-- The last run stopped (Arrêter, or the access it waited on taken back): said, not just its reflection left. -->
        {#if status === 'cancelled' && !running && !loading}<div class="stopped" role="status" data-testid="run-stopped"><Icon name="stop" size={13} /> Réponse arrêtée.</div>{/if}
        {#if thinkingNow && lastTurnIsUser}
          <div class="assistant"><div class="avatar" aria-hidden="true">{initial}</div><div class="body"><span class="working"><PanicDot />{#if longRun && stepNow}<span class="step">{stepNow}…</span>{/if}</span></div></div>
        {/if}
        {#each queued as m (m.id)}{@render user(m, true)}{/each}
        {#if failure}<div class="fail"><Icon name="alert" size={15} /> {failure}</div>{/if}
      </div>
    </div>
    {#if !atBottom}
      <button class="down" aria-label="Aller en bas" onclick={() => toBottom(true)}><Icon name="down" size={16} /></button>
    {/if}
    <div class="foot">
      {#if readonly}
        <div class="readonly"><Icon name="lock" size={15} /> Lecture seule : tâche d'équipe qui tourne au nom de {readonly}. Ses confirmations attendent {readonly}.</div>
      {:else if access === 'read'}
        <div class="readonly"><Icon name="lock" size={15} /> Lecture seule : conversation partagée par {nameOf(threadOwner)}.</div>
      {:else if kind === 'procedure'}
        <!-- A procedure (agent/src/procedure.rs) goes on by its steps, not by writing. -->
        <div class="readonly"><Icon name="layers" size={15} /> Procédure : elle avance seule et s'arrête pour vous demander votre accord. Elle ne se poursuit pas par écrit.</div>
      {:else}
        {#if othersGates && gates.length && !running}<div class="note"><Icon name="shield" size={14} /> Une confirmation attend la réponse de {nameOf(othersGates)}.</div>{/if}
        {#if access === 'write'}<div class="note"><Icon name="users" size={14} /> Partagée par {nameOf(threadOwner)} : l'assistant agit ici avec vos accès, et tout reste visible des personnes de la conversation.</div>{/if}
        <Composer images={app.me?.images} files={(access === 'owner' || access === 'write') && app.me?.files} fileMax={app.me?.file_max} voice={app.me?.voice} draft={back} {running} waiting={gates.length > 0 && !running} onsend={send} onstop={cancel} autofocus />
      {/if}
    </div>
    {#if prefs.panel}
      <Panel {id} messages={partial ? [...messages, partial] : messages} {running} {gates} {queued} {failure} {files} gatesFor={othersGates ? nameOf(othersGates) : null} onshare={load} nameOf={shared ? nameOf : null} />
    {/if}
  {/if}
</div>

{#snippet reportCard()}
  <div class="report">
    <div class="rhead"><Icon name="check" size={15} /> <strong>Compte rendu</strong>
      <span class="rmeta">{report.steps ? `${report.steps} action${report.steps > 1 ? 's' : ''}` : 'sans action'}{report.failed ? ` · ${report.failed} en échec` : ''}</span>
      <button class="rtoggle" aria-expanded={showSteps} onclick={() => (showSteps = !showSteps)}>{showSteps ? 'Masquer le déroulé' : 'Voir le déroulé'}</button>
    </div>
    {#if !showSteps}<div class="rbody"><Markdown text={report.text} /></div>
      {#each report.suggested as x (x.id)}<SkillSuggestion call={x.call} result={x.result} id={x.id} />{/each}
    {/if}
  </div>
{/snippet}

{#snippet user(m, waiting = false)}
  <div class="user" class:sending={m.sending} class:queued={waiting} data-turn={m.id} class:found={found === m.id}>
    {#if shared}<div class="author" class:mine={(m.author ?? threadOwner) === me}>{nameOf(m.author ?? threadOwner)}</div>{/if}
    {#if m.parts.some((p) => p.type === 'image')}
      <div class="imgs">
        {#each m.parts.filter((p) => p.type === 'image') as p}
          <a href={imgSrc(m, p)} target="_blank" rel="noopener"><img src={imgSrc(m, p)} alt="Envoyée" /></a>
        {/each}
      </div>
    {/if}
    {#each m.parts.filter((p) => p.type === 'text') as p}<div class="bubble">{p.text}</div>{/each}
    {#if m.parts.some((p) => p.type === 'file')}
      <div class="files">
        {#each m.parts.filter((p) => p.type === 'file') as p}
          {#if p.id}
            <a class="file" href={api.file(id, p.id)} target="_blank" rel="noopener" title={p.name}><Icon name="file" size={15} /><span class="fname">{p.name}</span><span class="fsize">{size(p.size)}</span></a>
          {:else}
            <span class="file" title={p.name}><Icon name="file" size={15} /><span class="fname">{p.name}</span><span class="fsize">{size(p.size)}</span></span>
          {/if}
        {/each}
      </div>
    {/if}
    {#if waiting}<div class="later">Sera lu à la prochaine étape</div>{/if}
  </div>
{/snippet}

{#snippet part(p)}
  {#if p.type === 'text'}
    <Markdown text={p.text} streaming={p.streaming} />
  {:else if p.type === 'thinking' && p.text.trim()}
    <details class="think" open={prefs.tools === 'open'}><summary><Icon name="spark" size={14} /> Réflexion</summary><div>{p.text}</div></details>
  {:else if p.type === 'tool_call' && isNote(p.name)}
    <Improvement call={p} result={view.results.get(p.id)} live={running} />
  {:else if p.type === 'tool_call' && remembered(p, view.results.get(p.id))}
    {@const whose = p.author ?? threadOwner}
    <!-- Whose memory it went to: the member the run was for. -->

    <Remembered call={p} result={view.results.get(p.id)} live={running} of={whose && whose !== me ? nameOf(whose) : null} />
  {:else if p.type === 'tool_call' && suggestionId(p, view.results.get(p.id))}
    <SkillSuggestion call={p} result={view.results.get(p.id)} id={suggestionId(p, view.results.get(p.id))} live={running} />
  {:else if p.type === 'tool_call' && pullRequest(p, view.results.get(p.id))}
    <PullRequest call={p} result={view.results.get(p.id)} pr={pullRequest(p, view.results.get(p.id))} live={running} />
  {:else if p.type === 'tool_call' && releaseOf(p, view.results.get(p.id))}
    <ReleaseRun commit={releaseOf(p, view.results.get(p.id)).commit} result={view.results.get(p.id)} />
  {:else if p.type === 'tool_call' && p.id === lastBrowser}
    <Tool call={p} result={view.results.get(p.id)} gate={view.gateOf.get(p.id)} live={running} expanded={prefs.tools === 'open'} onanswer={canAnswer ? answer : null} />
    <BrowserCard thread={id} result={view.results.get(p.id)} live={running} />
  {:else if p.type === 'tool_call' && procedureId(p, view.results.get(p.id))}
    <a class="proclink" href="{base}/t/{procedureId(p, view.results.get(p.id))}"><Icon name="layers" size={15} /> Procédure lancée : relance de la facture {p.args?.invoice ?? ''} <span>Ouvrir</span></a>
  {:else if p.type === 'tool_call' && view.subGroups.has(p.id)}
    <SubGroup calls={view.subGroups.get(p.id)} />
  {:else if p.type === 'tool_call' && view.subHidden.has(p.id)}
  {:else if p.type === 'tool_call'}
    <Tool call={p} result={view.results.get(p.id)} gate={view.gateOf.get(p.id)} live={running} expanded={prefs.tools === 'open'} onanswer={canAnswer ? answer : null} onServer={kind === 'scheduled' || kind === 'background'} />
  {:else if p.type === 'gate'}
    <Tool call={p} gate={p} live={running} onanswer={canAnswer ? answer : null} />
  {:else if p.type === 'error'}
    <div class="fail"><Icon name="alert" size={15} /> {p.text}</div>
  {/if}
{/snippet}

<style>
  .chat { position: relative; display: flex; flex-direction: column; flex: 1; min-height: 0; }
  .scroll { flex: 1; overflow-y: auto; overscroll-behavior: contain; }
  .col, .foot { width: 100%; max-width: 800px; margin: 0 auto; padding: 0 26px; }
  .col { padding-top: 26px; padding-bottom: 26px; display: flex; flex-direction: column; gap: 16px; }
  .foot { padding-bottom: max(16px, env(safe-area-inset-bottom)); padding-top: 4px; }

  /* The side panel: a column on a wide screen (Panel.svelte places itself). */
  .chat.with-panel { display: grid; grid-template-columns: minmax(0, 1fr) 300px; grid-template-rows: minmax(0, 1fr) auto; }
  .with-panel > .scroll { grid-column: 1; grid-row: 1; }
  .with-panel > .foot { grid-column: 1; grid-row: 2; }
  .with-panel > .down { left: calc(50% - 150px); }

  /* A message opened from the search: marked a moment. */
  .found { border-radius: var(--wg-radius-md); animation: found 2.6s ease both; }
  @keyframes found { 0%, 60% { box-shadow: 0 0 0 6px var(--accent-soft); background: var(--accent-soft); } 100% { box-shadow: 0 0 0 6px transparent; background: transparent; } }
  @media (prefers-reduced-motion: reduce) { .found { animation: none; outline: 2px solid var(--accent); outline-offset: 4px; } }
  .user.queued .bubble { background: transparent; border: 1px dashed color-mix(in srgb, var(--accent) 45%, var(--line)); }
  .later { font-size: 12px; color: var(--accent-text); }
  .stopped { display: flex; align-items: center; gap: 6px; margin: -6px 0 0 36px; font-size: 13px; color: var(--muted); }
  .files { display: flex; gap: 6px; flex-wrap: wrap; justify-content: flex-end; max-width: 100%; }
  .file { display: inline-flex; align-items: center; gap: 6px; max-width: 100%; padding: 6px 10px; border: 1px solid var(--line); border-radius: 10px; background: var(--surface); color: var(--ink); text-decoration: none; font-size: 13px; }
  a.file:hover { border-color: var(--accent); }
  .file :global(svg) { flex: none; color: var(--muted); }
  .fname { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fsize { flex: none; font-size: 12px; color: var(--faint); }

  /* Compact mode: a run of actions in one line. */
  .fold { border: 1px solid var(--wg-code-line); border-radius: var(--wg-radius-md); background: var(--wg-code-bg); margin: 6px 0; font-size: 12.5px; }
  .fold-row { display: flex; align-items: center; gap: 8px; width: 100%; min-width: 0; padding: 7px 10px; border: 0; background: none; cursor: pointer; text-align: left; }
  .fold-row:hover { background: var(--sand); border-radius: 10px; }
  .fold .dot { display: inline-flex; align-items: center; justify-content: center; width: 20px; height: 20px; border-radius: 6px; border: 1px solid var(--wg-code-line); color: var(--wg-ok); flex: none; }
  .fold[data-state='running'] .dot { color: var(--muted); }
  .fold[data-state='error'] .dot { color: var(--wg-error); }
  .count { flex: none; font-weight: 550; }
  .labels { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--faint); font-size: 12.5px; }
  .fold .chev { display: inline-flex; color: var(--faint); transition: transform .15s; flex: none; }
  .fold .chev.open { transform: rotate(90deg); }
  .fold-items { padding: 0 8px 4px; }
  .spin { width: 12px; height: 12px; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }

  .user { align-self: flex-end; max-width: min(570px, 85%); display: flex; flex-direction: column; align-items: flex-end; gap: 6px; }
  .user.sending { opacity: .7; }
  .bubble { background: var(--wg-surface-2); border: 1px solid var(--wg-line-2); color: var(--wg-text); font-size: 13.5px; line-height: 1.55; padding: 12px 16px; border-radius: 15px 15px 4px 15px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .imgs { display: flex; gap: 6px; flex-wrap: wrap; justify-content: flex-end; }
  .imgs img { max-width: 220px; max-height: 220px; border-radius: 12px; border: 1px solid var(--line); display: block; object-fit: cover; }

  .assistant { display: flex; gap: 11px; align-items: flex-start; }
  .avatar { flex: none; width: 25px; height: 25px; border-radius: 50%; background: var(--wg-avatar); color: var(--wg-bg); font-weight: 700; font-size: 12px; display: inline-flex; align-items: center; justify-content: center; margin-top: 1px; }
  .body { flex: 1; min-width: 0; }
  .body :global(.md) { margin: 2px 0 6px; font-size: 13.5px; line-height: 1.62; color: var(--wg-text-2); }

  .think { margin: 0 0 8px; font-size: 13.5px; color: var(--muted); }
  .think summary { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; list-style: none; padding: 2px 8px; border-radius: 8px; color: var(--faint); }
  .think summary::-webkit-details-marker { display: none; }
  .think summary:hover { background: var(--sand); }
  .think div { margin: 6px 0 0 6px; padding-left: 12px; border-left: 2px solid var(--line); white-space: pre-wrap; }

  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: var(--wg-radius-md); border: 1px solid color-mix(in srgb, var(--wg-error) 45%, var(--wg-line)); color: var(--wg-error); font-size: 14px; margin-top: 8px; }
  .author { font-size: 12px; color: var(--wg-muted); padding: 0 4px; }
  .author.mine { color: var(--accent-text); }
  .note { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--wg-muted); padding: 0 2px 6px; }
  .readonly { display: flex; align-items: center; gap: 8px; padding: 10px 14px; border-radius: var(--wg-radius-md); border: 1px dashed var(--wg-line); color: var(--wg-muted); font-size: 14px; }
  .proclink { display: flex; align-items: center; gap: 8px; margin: 6px 0; padding: 10px 14px; border-radius: var(--wg-radius-md); border: 1px solid var(--wg-line); background: var(--surface); color: var(--wg-text); font-size: 14px; text-decoration: none; }
  .proclink span { margin-left: auto; color: var(--accent-text); font-size: 13px; }

  /* Shown 1.8 times bigger (it grows over its padding, from the left), and closer to the input below. */
  .working { display: inline-flex; padding: 2px 0; margin-bottom: -10px; }
  .report { align-self: stretch; border: 1px solid var(--wg-line); border-radius: var(--wg-radius-md); background: var(--wg-surface); padding: 12px 14px; display: grid; gap: 8px; }
  .rhead { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; color: var(--ok); }
  .rhead strong { color: var(--wg-text); }
  .rmeta { font-size: 13px; color: var(--wg-muted); }
  .rtoggle { margin-left: auto; border: 0; background: none; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; padding: 0; }
  .rbody :global(.md) { margin: 0; }
  .working :global(.pd) { transform: scale(1.8); transform-origin: left center; }
  .working { align-items: center; gap: 8px; }
  .step { margin-left: 26px; font-size: 13px; color: var(--wg-muted); animation: fadein .4s ease both; }
  @keyframes fadein { from { opacity: 0 } to { opacity: 1 } }
  @media (prefers-reduced-motion: reduce) { .step { animation: none } }
  .loading { display: flex; justify-content: center; }

  .down { position: absolute; left: 50%; bottom: 110px; transform: translateX(-50%); width: 34px; height: 34px; border-radius: 50%; border: 1px solid var(--wg-line-2); background: var(--surface); color: var(--ink); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; box-shadow: var(--shadow); }

  .empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 14px; padding: 24px; text-align: center; }
  .empty h1 { font: 600 26px/1.25 var(--title); margin: 0; letter-spacing: -.01em; max-width: 560px; }
  .empty p { margin: 0; color: var(--muted); }
  .shared { display: flex; align-items: flex-start; gap: 8px; margin: 0 0 8px; padding: 9px 12px; border: 1px solid var(--wg-line-2); border-radius: var(--wg-radius-md); background: var(--wg-surface); color: var(--wg-muted); font-size: 13.5px; text-align: left; }
  .shared :global(svg) { flex: none; margin-top: 2px; color: var(--wg-accent-3); }
  .shared.lost :global(svg) { color: var(--wg-error); }
  .sugg { display: flex; flex-wrap: wrap; gap: 8px; justify-content: center; max-width: 640px; margin-top: 6px; }
  .sugg button { border: 1px solid var(--line); background: var(--surface); border-radius: 999px; padding: 7px 14px; cursor: pointer; font-size: 14px; color: var(--muted); }
  .sugg button:hover { border-color: var(--accent); color: var(--ink); }
  @media (max-width: 860px) { .chat.with-panel { display: flex; } }
  @media (max-width: 640px) { .col, .foot { padding-left: 14px; padding-right: 14px; } .empty h1 { font-size: 21px; } }
</style>
