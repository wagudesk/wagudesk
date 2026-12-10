<script module>
  // A first message written on the new-conversation screen: sent by the
  // thread's page once it listens (so nothing of the answer is missed).
  let outbox = null
</script>

<script>
  import { onDestroy, onMount, tick } from 'svelte'
  import { goto } from '$app/navigation'
  import { base } from './base.js'
  import { api, listen } from './api.js'
  import { app, refreshThreads, refreshCredit, touchThread } from './state.svelte.js'
  import Markdown from './Markdown.svelte'
  import Tool from './Tool.svelte'
  import Improvement from './Improvement.svelte'
  import { isNote } from './tools.js'
  import Composer from './Composer.svelte'
  import Icon from './Icon.svelte'

  let { id = null } = $props()

  let messages = $state([])
  let gates = $state([])
  let partial = $state(null)
  let running = $state(false)
  let failure = $state('')
  let loading = $state(true)
  let missing = $state(false)
  let scroller = $state()
  let atBottom = $state(true)
  let stop = null
  let closed = false

  // ---------- the thread and its events ----------
  async function load() {
    try {
      const t = await api.thread(id)
      messages = t.messages
      gates = t.gates ?? []
      partial = t.partial
      running = t.running
      loading = false
      await tick()
      toBottom(true)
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
      if (d.status === 'running') { failure = ''; return }
      partial = null
      if (d.status === 'failed') failure = d.error || 'La réponse a échoué.'
      if (d.status === 'waiting') gates = d.gates ?? []
      refreshThreads()
      refreshCredit()
    } else if (name === 'delta') {
      if (!partial || partial.id !== d.message_id) partial = { id: d.message_id, role: 'assistant', parts: [] }
      merge(partial.parts, d.parts)
      follow()
    } else if (name === 'partial') {
      partial = d
    } else if (name === 'message') {
      const i = messages.findIndex((m) => m.id === d.id)
      if (i >= 0) messages[i] = d
      else messages.push(d)
      if (partial?.id === d.id || d.role === 'assistant') partial = null
      for (const p of d.parts) if (p.type === 'gate' && p.answer === null && !gates.some((g) => g.id === p.id)) gates.push(p)
      follow()
    } else if (name === 'gate') {
      gates = gates.filter((g) => g.id !== d.id)
      for (const m of messages) for (const p of m.parts) if (p.type === 'gate' && p.id === d.id) p.answer = d.answer
    }
  }

  // ---------- writing ----------
  async function send({ text, images }) {
    failure = ''
    if (!id) {
      const tid = crypto.randomUUID()
      try { await api.create(tid) } catch (e) { failure = e.message; return }
      outbox = { id: tid, text, images }
      touchThread(tid, text.slice(0, 80) || 'Image')
      goto(`${base}/t/${tid}`)
      return
    }
    await post(text, images)
  }

  async function post(text, images) {
    const mid = crypto.randomUUID()
    const parts = []
    images.forEach((img, n) => parts.push({ type: 'image', mime: img.mime, n, url: img.url }))
    if (text) parts.push({ type: 'text', text })
    messages.push({ id: mid, role: 'user', created: Date.now() / 1000, parts, sending: true })
    // Writing instead of answering: the open gates are refused.
    for (const g of gates) for (const m of messages) for (const p of m.parts) if (p.type === 'gate' && p.id === g.id) p.answer = 'deny'
    gates = []
    running = true
    touchThread(id, text.slice(0, 80))
    await tick()
    toBottom(true)
    try {
      await api.send(id, { id: mid, text, images: images.map(({ mime, data }) => ({ mime, data })) })
    } catch (e) {
      running = false
      failure = e.status === 409 ? 'Une réponse est déjà en cours.' : e.message
      messages = messages.filter((m) => m.id !== mid)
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
        .map((p) => ({ ...p, mid: m.id, streaming: m === partial }))
      const last = turns.at(-1)
      if (last?.role === 'assistant') last.parts.push(...parts)
      else turns.push({ role: 'assistant', key: m.id, parts })
    }
    return { turns, results, gateOf }
  })

  const thinkingNow = $derived(running && !(partial?.parts ?? []).some((p) => p.type === 'text' && p.text.trim()))
  const lastTurnIsUser = $derived(view.turns.at(-1)?.role !== 'assistant')
  const imgSrc = (m, p) => p.url ?? api.image(id, m.id, p.n)

  const SUGGESTIONS = [
    'Montre-moi les pages de mon site',
    'Qu\'est-ce que tu sais faire pour moi ?',
    'Aide-moi à écrire un mail à un client',
  ]

  // ---------- life ---------- (a new id: a new component, see t/[id])
  onMount(() => {
    if (!id) return
    load().then(() => {
      if (closed || missing) return
      open()
      if (outbox?.id === id) {
        const o = outbox
        outbox = null
        // The listener opens first: then the message goes.
        setTimeout(() => post(o.text, o.images), 150)
      }
    })
  })
  onDestroy(() => { closed = true; stop?.() })
</script>

<div class="chat">
  {#if missing}
    <div class="empty"><h1>Conversation introuvable</h1><p>Elle a peut-être été supprimée.</p><a class="btn" href="{base}/">Nouvelle conversation</a></div>
  {:else if !id}
    <div class="empty">
      <img src="{base}/brand/icon.svg" alt="" width="56" height="56" />
      <h1>Bonjour{app.me?.name ? ` ${app.me.name.split(' ')[0]}` : ''}, que fait-on aujourd'hui ?</h1>
      <div class="sugg">
        {#each SUGGESTIONS as s}<button onclick={() => send({ text: s, images: [] })}>{s}</button>{/each}
      </div>
    </div>
    <div class="foot"><Composer images={app.me?.images} onsend={send} autofocus />{#if failure}<div class="fail">{failure}</div>{/if}</div>
  {:else}
    <div class="scroll" bind:this={scroller} {onscroll}>
      <div class="col">
        {#if loading}<div class="loading"><span class="dots"><i></i><i></i><i></i></span></div>{/if}
        {#each view.turns as turn (turn.key)}
          {#if turn.role === 'user'}
            <div class="user" class:sending={turn.m.sending}>
              {#if turn.m.parts.some((p) => p.type === 'image')}
                <div class="imgs">
                  {#each turn.m.parts.filter((p) => p.type === 'image') as p}
                    <a href={imgSrc(turn.m, p)} target="_blank" rel="noopener"><img src={imgSrc(turn.m, p)} alt="Envoyée" /></a>
                  {/each}
                </div>
              {/if}
              {#each turn.m.parts.filter((p) => p.type === 'text') as p}<div class="bubble">{p.text}</div>{/each}
            </div>
          {:else}
            <div class="assistant">
              <div class="avatar"><img src="{base}/brand/icon.svg" alt="" width="28" height="28" /></div>
              <div class="body">
                {#each turn.parts as p, i (p.mid + ':' + i)}
                  {#if p.type === 'text'}
                    <Markdown text={p.text} streaming={p.streaming} />
                  {:else if p.type === 'thinking' && p.text.trim()}
                    <details class="think"><summary><Icon name="spark" size={14} /> Réflexion</summary><div>{p.text}</div></details>
                  {:else if p.type === 'tool_call' && isNote(p.name)}
                    <Improvement call={p} result={view.results.get(p.id)} live={running} />
                  {:else if p.type === 'tool_call'}
                    <Tool call={p} result={view.results.get(p.id)} gate={view.gateOf.get(p.id)} live={running} onanswer={answer} />
                  {:else if p.type === 'gate'}
                    <Tool call={p} gate={p} live={running} onanswer={answer} />
                  {:else if p.type === 'error'}
                    <div class="fail"><Icon name="alert" size={15} /> {p.text}</div>
                  {/if}
                {/each}
                {#if thinkingNow && view.turns.at(-1) === turn}<span class="dots"><i></i><i></i><i></i></span>{/if}
              </div>
            </div>
          {/if}
        {/each}
        {#if thinkingNow && lastTurnIsUser}
          <div class="assistant"><div class="avatar"><img src="{base}/brand/icon.svg" alt="" width="28" height="28" /></div><div class="body"><span class="dots"><i></i><i></i><i></i></span></div></div>
        {/if}
        {#if failure}<div class="fail"><Icon name="alert" size={15} /> {failure}</div>{/if}
      </div>
    </div>
    {#if !atBottom}
      <button class="down" aria-label="Aller en bas" onclick={() => toBottom(true)}><Icon name="down" size={16} /></button>
    {/if}
    <div class="foot">
      <Composer images={app.me?.images} {running} waiting={gates.length > 0 && !running} onsend={send} onstop={cancel} autofocus />
    </div>
  {/if}
</div>

<style>
  .chat { position: relative; display: flex; flex-direction: column; flex: 1; min-height: 0; }
  .scroll { flex: 1; overflow-y: auto; overscroll-behavior: contain; }
  .col, .foot { width: 100%; max-width: 780px; margin: 0 auto; padding: 0 20px; }
  .col { padding-top: 24px; padding-bottom: 24px; display: flex; flex-direction: column; gap: 22px; }
  .foot { padding-bottom: max(16px, env(safe-area-inset-bottom)); padding-top: 4px; }

  .user { align-self: flex-end; max-width: 85%; display: flex; flex-direction: column; align-items: flex-end; gap: 6px; }
  .user.sending { opacity: .7; }
  .bubble { background: var(--sand-2); padding: 9px 14px; border-radius: 18px 18px 6px 18px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .imgs { display: flex; gap: 6px; flex-wrap: wrap; justify-content: flex-end; }
  .imgs img { max-width: 220px; max-height: 220px; border-radius: 12px; border: 1px solid var(--line); display: block; object-fit: cover; }

  .assistant { display: flex; gap: 12px; align-items: flex-start; }
  .avatar { flex: none; padding-top: 1px; }
  .avatar img { display: block; border-radius: 8px; }
  .body { flex: 1; min-width: 0; }
  .body :global(.md) { margin: 2px 0 6px; }

  .think { margin: 0 0 8px; font-size: 13.5px; color: var(--muted); }
  .think summary { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; list-style: none; padding: 2px 8px; border-radius: 8px; color: var(--faint); }
  .think summary::-webkit-details-marker { display: none; }
  .think summary:hover { background: var(--sand); }
  .think div { margin: 6px 0 0 6px; padding-left: 12px; border-left: 2px solid var(--line); white-space: pre-wrap; }

  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-top: 8px; }

  .dots { display: inline-flex; gap: 4px; padding: 10px 2px; }
  .dots i { width: 6px; height: 6px; border-radius: 50%; background: var(--faint); animation: blink 1.2s infinite ease-in-out; }
  .dots i:nth-child(2) { animation-delay: .15s; } .dots i:nth-child(3) { animation-delay: .3s; }
  @keyframes blink { 0%, 80%, 100% { opacity: .25; } 40% { opacity: 1; } }
  .loading { display: flex; justify-content: center; }

  .down { position: absolute; left: 50%; bottom: 110px; transform: translateX(-50%); width: 34px; height: 34px; border-radius: 50%; border: 1px solid var(--line); background: var(--surface); color: var(--ink); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; box-shadow: var(--shadow); }

  .empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 14px; padding: 24px; text-align: center; }
  .empty h1 { font: 600 26px/1.25 var(--title); margin: 0; letter-spacing: -.01em; max-width: 560px; }
  .empty p { margin: 0; color: var(--muted); }
  .sugg { display: flex; flex-wrap: wrap; gap: 8px; justify-content: center; max-width: 640px; margin-top: 6px; }
  .sugg button { border: 1px solid var(--line); background: var(--surface); border-radius: 999px; padding: 7px 14px; cursor: pointer; font-size: 14px; color: var(--muted); }
  .sugg button:hover { border-color: var(--accent); color: var(--ink); }
  @media (max-width: 640px) { .col, .foot { padding-left: 12px; padding-right: 12px; } .empty h1 { font-size: 21px; } }
</style>
