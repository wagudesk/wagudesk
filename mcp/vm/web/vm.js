// Injected into IronClaw's WebUI by the gateway: the user's code workspace.
// - A WebSocket to mcp-vm (/__wgd/vm/bridge, signed in by the gateway): the
//   assistant's vm_* tool calls arrive here.
// - The VM itself in a same-origin iframe (frame.html: its own CSP, unkernel
//   in workers), started in the background by vm_use (or by the Terminal
//   button), thrown away by the next vm_use, vm_stop or leaving the page.
// - A "Terminal" button in the WebUI's top bar shows or hides the drawer
//   holding that iframe (over the chat column, with its own bar).
(() => {
  const BASE = '/__wgd/vm/'
  let btn = null
  let drawer = null
  let frame = null
  let waiter = null // { resolve, reject } until the current frame is ready
  let alive = null // resolves at the frame's first message: it listens from then on
  let onAlive = null
  let ws = null
  let replaced = false
  let retry = 1000
  let seq = 0
  const calls = new Map()
  let state = 'off', stateText = ''

  // The WebUI's own tokens (theme.css): the button looks like the top bar's.
  const css = `
    #wgd-vm-btn { display: inline-flex; align-items: center; gap: 6px; height: 32px; padding: 0 10px; border: 0;
      border-radius: 8px; background: transparent; color: var(--v2-text-muted, #5b6075);
      font: 500 13px var(--font-sans, system-ui), sans-serif; cursor: pointer; white-space: nowrap; }
    #wgd-vm-btn:hover { background: var(--v2-surface-muted, #f0ebe3); color: var(--v2-text-strong, #1a1d3a); }
    #wgd-vm-btn[aria-pressed=true] { background: var(--v2-accent-soft, #efebff); color: var(--v2-accent-text, #6d4ae8); }
    #wgd-vm-btn:focus-visible { outline: 2px solid var(--v2-accent, #6d4ae8); outline-offset: 1px; }
    #wgd-vm-btn svg { width: 16px; height: 16px; flex: none; }
    #wgd-vm-btn .wgd-dot { width: 7px; height: 7px; border-radius: 50%; display: none; }
    #wgd-vm-btn[data-state=booting] .wgd-dot { display: block; background: #e5a823; animation: wgd-pulse 1s infinite alternate; }
    #wgd-vm-btn[data-state=ready] .wgd-dot { display: block; background: #3fb950; }
    #wgd-vm-btn[data-state=error] .wgd-dot { display: block; background: #f85149; }
    #wgd-vm-btn.wgd-float { position: fixed; right: 16px; bottom: 16px; z-index: 2147483000;
      background: var(--v2-surface, #fff); border: 1px solid var(--v2-panel-border, #e6e1d8); }
    @keyframes wgd-pulse { to { opacity: .35; } }
    @media (prefers-reduced-motion: reduce) { #wgd-vm-btn .wgd-dot { animation: none !important; } }
    @media (max-width: 640px) { #wgd-vm-btn .wgd-label { display: none; } }
    #wgd-vm-drawer { position: fixed; left: 0; right: 0; bottom: 0; height: 45vh; z-index: 40; display: flex;
      flex-direction: column; border-top: 1px solid var(--v2-panel-border, #33375c);
      box-shadow: 0 -8px 24px rgba(0,0,0,.18); background: #12142a; }
    #wgd-vm-drawer[hidden] { display: none; }
    #wgd-vm-bar { display: flex; align-items: center; gap: 8px; height: 36px; padding: 0 8px 0 14px; flex: none;
      background: var(--v2-surface, #1a1d3a); color: var(--v2-text, #f3f1ec);
      font: 500 13px var(--font-sans, system-ui), sans-serif; border-bottom: 1px solid var(--v2-panel-border, #33375c); }
    #wgd-vm-bar .wgd-state { color: var(--v2-text-muted, #a9adc4); font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    #wgd-vm-bar button { margin-left: auto; display: grid; place-items: center; width: 28px; height: 28px; border: 0;
      border-radius: 8px; background: transparent; color: var(--v2-text-muted, #a9adc4); cursor: pointer; }
    #wgd-vm-bar button:hover { background: var(--v2-surface-muted, #262a4d); color: var(--v2-text-strong, #fff); }
    #wgd-vm-drawer iframe { flex: 1; width: 100%; min-height: 0; border: 0; display: block; }`

  const ICON = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m8 8-4 4 4 4M16 8l4 4-4 4M13.5 5l-3 14"/></svg>'
  const CLOSE = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"/></svg>'
  const STATES = { off: 'Éteint', booting: 'Démarrage…', ready: 'Prêt', error: 'Erreur' }

  const send = (o) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(o)) }

  function setState(s, text = '') {
    state = s; stateText = text
    if (btn) { btn.dataset.state = s; btn.title = text ? `Terminal : ${text}` : 'Terminal' }
    const st = drawer?.querySelector('.wgd-state')
    if (st) st.textContent = text || STATES[s] || ''
    send({ event: 'state', state: s, text })
  }

  /** A fresh machine (the previous one, if any, is thrown away). */
  function startFrame() {
    stopFrame()
    ensureDrawer()
    frame = document.createElement('iframe')
    frame.src = BASE + 'frame.html'
    frame.title = 'Espace de code'
    alive = new Promise((resolve) => { onAlive = resolve })
    const ready = new Promise((resolve, reject) => { waiter = { resolve, reject } })
    ready.catch(() => {})
    drawer.append(frame)
    return ready
  }

  function stopFrame() {
    if (!frame) return
    frame.remove()
    frame = null
    waiter?.reject(new Error('the machine was stopped'))
    waiter = null
    for (const [, c] of calls) c.reject(new Error('the machine was stopped'))
    calls.clear()
    setState('off')
  }

  async function frameCall(op, args) {
    const target = frame
    await alive
    if (!frame || frame !== target) throw new Error('the machine was stopped')
    return new Promise((resolve, reject) => {
      const id = ++seq
      calls.set(id, { resolve, reject })
      frame.contentWindow.postMessage({ type: 'wgd-vm-call', id, op, args }, location.origin)
    })
  }

  async function handle(req) {
    try {
      let result
      if (req.op === 'use') {
        // The frame answers `setup` once booted (it queues calls until then).
        startFrame()
        result = await frameCall('setup', req.args)
      } else if (req.op === 'stop') {
        const had = !!frame
        stopFrame()
        result = had ? 'Stopped: the machine and everything in it is gone.' : 'No machine was running.'
      } else {
        if (!frame) throw new Error('No workspace machine: call vm_use first (each machine starts empty; nothing is kept).')
        result = await frameCall(req.op, req.args)
      }
      send({ id: req.id, ok: true, result })
    } catch (e) {
      send({ id: req.id, ok: false, error: String(e?.message ?? e) })
    }
  }

  function connect() {
    if (ws && ws.readyState <= WebSocket.OPEN) return
    replaced = false
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE}bridge`)
    ws.onopen = () => { retry = 1000; send({ event: 'state', state, text: stateText }) }
    ws.onmessage = (e) => {
      let m
      try { m = JSON.parse(e.data) } catch { return }
      if (m.event === 'replaced') { replaced = true; return }
      if (m.id != null && m.op) void handle(m)
    }
    ws.onclose = () => {
      ws = null
      if (replaced) return // another tab of this user took over; focusing this one takes it back
      setTimeout(connect, retry)
      retry = Math.min(retry * 2, 30_000)
    }
  }

  /** The drawer: in <body> for good (moving an iframe reloads it, and the
   *  machine with it), placed over the chat column, not the sidebar. */
  function ensureDrawer() {
    if (drawer) return
    drawer = document.createElement('div')
    drawer.id = 'wgd-vm-drawer'
    drawer.hidden = true
    drawer.setAttribute('role', 'region')
    drawer.setAttribute('aria-label', 'Terminal')
    const bar = document.createElement('div')
    bar.id = 'wgd-vm-bar'
    const title = document.createElement('span')
    title.textContent = 'Terminal'
    const st = document.createElement('span')
    st.className = 'wgd-state'
    st.textContent = STATES[state] || ''
    const close = document.createElement('button')
    close.type = 'button'
    close.setAttribute('aria-label', 'Fermer le terminal')
    close.title = 'Fermer (la machine continue)'
    close.innerHTML = CLOSE
    close.addEventListener('click', () => show(false))
    bar.append(title, st, close)
    drawer.append(bar)
    document.body.append(drawer)
    place()
  }

  function show(on) {
    ensureDrawer()
    drawer.hidden = !on
    btn?.setAttribute('aria-pressed', String(on))
    place()
  }

  /** The button in the top bar's group of icons (the app re-renders it: put
   *  it back each time), floating only when there is no top bar. */
  let ro = null, watched = null, queued = false
  function place() {
    if (!btn) return
    const header = document.querySelector('header')
    const group = header?.querySelector(':scope > .ml-auto') || header?.lastElementChild
    if (group && header) {
      // After the credit pill (brand/ui.js), if shown: first of the icons otherwise.
      const credit = document.getElementById('wgd-credit')
      if (credit && credit.parentElement === group) { if (credit.nextElementSibling !== btn) credit.after(btn) }
      else if (btn.parentElement !== group) group.prepend(btn)
      btn.classList.remove('wgd-float')
    } else if (btn.parentElement !== document.body) {
      document.body.append(btn)
      btn.classList.add('wgd-float')
    }
    if (header && header !== watched && 'ResizeObserver' in window) {
      ro ??= new ResizeObserver(() => place())
      if (watched) ro.unobserve(watched)
      ro.observe(header)
      watched = header
    }
    if (drawer) drawer.style.left = `${header ? Math.max(0, header.getBoundingClientRect().left) : 0}px`
  }
  function schedule() {
    if (queued) return
    queued = true
    requestAnimationFrame(() => { queued = false; place() })
  }

  function init() {
    const style = document.createElement('style')
    style.textContent = css
    document.head.append(style)
    btn = document.createElement('button')
    btn.id = 'wgd-vm-btn'
    btn.type = 'button'
    btn.title = 'Terminal'
    btn.setAttribute('aria-pressed', 'false')
    btn.innerHTML = `${ICON}<span class="wgd-label">Terminal</span><span class="wgd-dot" aria-hidden="true"></span>`
    btn.dataset.state = state
    btn.addEventListener('click', () => {
      if (!frame) startFrame()
      show(drawer.hidden)
    })
    place()
    new MutationObserver(schedule).observe(document.body, { childList: true, subtree: true })
    addEventListener('resize', schedule)
    addEventListener('message', (e) => {
      if (e.origin !== location.origin || !frame || e.source !== frame.contentWindow) return
      const d = e.data
      if (d?.type === 'wgd-vm') {
        onAlive?.()
        setState(d.state, d.text)
        if (d.state === 'ready') waiter?.resolve()
        if (d.state === 'error') waiter?.reject(new Error(d.text))
      } else if (d?.type === 'wgd-vm-reply') {
        const c = calls.get(d.id)
        if (!c) return
        calls.delete(d.id)
        d.ok ? c.resolve(d.result) : c.reject(new Error(d.error))
      }
    })
    addEventListener('focus', () => { if (replaced) connect() })
    connect()
  }

  if (document.body) init()
  else addEventListener('DOMContentLoaded', init)
})()
