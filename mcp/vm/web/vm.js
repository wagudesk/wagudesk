// Injected into IronClaw's WebUI by the gateway: the user's code workspace.
// - A WebSocket to mcp-vm (/__wgd/vm/bridge, signed in by the gateway): the
//   assistant's vm_* tool calls arrive here.
// - The VM itself in a same-origin iframe (frame.html: its own CSP, unkernel
//   in workers), started in the background by vm_use (or by the Terminal
//   button), thrown away by the next vm_use, vm_stop or leaving the page.
// - A "Terminal" button shows or hides the drawer holding that iframe.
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

  const css = `
    #wgd-vm-btn { position: fixed; right: 16px; bottom: 16px; z-index: 2147483000; border: 1px solid #33375c;
      background: #1a1d3a; color: #f3f1ec; border-radius: 10px; padding: 6px 12px; font: 500 13px Inter, system-ui, sans-serif; cursor: pointer; }
    #wgd-vm-btn[data-state=booting]::after { content: " …"; }
    #wgd-vm-btn[data-state=ready]::before { content: "● "; color: #5fd47a; }
    #wgd-vm-btn[data-state=error]::before { content: "● "; color: #f85149; }
    #wgd-vm-drawer { position: fixed; left: 0; right: 0; bottom: 0; height: 45vh; z-index: 2147482999;
      border-top: 1px solid #33375c; box-shadow: 0 -8px 24px rgba(0,0,0,.3); background: #12142a; }
    #wgd-vm-drawer[hidden] { display: none; }
    #wgd-vm-drawer iframe { width: 100%; height: 100%; border: 0; display: block; }`

  const send = (o) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(o)) }

  function setState(s, text = '') {
    state = s; stateText = text
    if (btn) { btn.dataset.state = s; btn.title = text }
    send({ event: 'state', state: s, text })
  }

  /** A fresh machine (the previous one, if any, is thrown away). */
  function startFrame() {
    stopFrame()
    if (!drawer) {
      drawer = document.createElement('div')
      drawer.id = 'wgd-vm-drawer'
      drawer.hidden = true
      document.body.append(drawer)
    }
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

  function init() {
    const style = document.createElement('style')
    style.textContent = css
    document.head.append(style)
    btn = document.createElement('button')
    btn.id = 'wgd-vm-btn'
    btn.type = 'button'
    btn.textContent = 'Terminal'
    btn.dataset.state = state
    btn.addEventListener('click', () => {
      if (!frame) startFrame()
      drawer.hidden = !drawer.hidden
    })
    document.body.append(btn)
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
