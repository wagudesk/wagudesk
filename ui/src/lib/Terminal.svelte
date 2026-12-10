<script>
  // The code workspace's drawer, under the chat in its column (vm.svelte.js).
  // Always in the layout: hiding it keeps the machine running; the iframe is
  // only made again when the machine (re)starts.
  import { vm, STATES, start, show, setFrame } from './vm.svelte.js'
  import Icon from './Icon.svelte'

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

  function reset() {
    if (!confirm('Réinitialiser la machine ?\n\nTout ce qu\'elle contient (fichiers, paquets installés) est effacé de ce navigateur, et elle repart de l\'image de base. Le travail poussé sur git n\'est pas touché.')) return
    start(true)
  }

  function frame(el) {
    setFrame(el)
    return () => setFrame(null)
  }
</script>

<svelte:window onresize={() => (height = clamp(height))} />

<section class="drawer" class:dragging hidden={!vm.open} style="height:{height}px" aria-label="Terminal">
  <div class="grip" role="separator" aria-orientation="horizontal" aria-label="Hauteur du terminal" aria-valuenow={height}
    title="Glisser pour changer la hauteur" tabindex="0"
    onpointerdown={drag} ondblclick={() => set(innerHeight * 0.45)} onkeydown={keys}></div>
  <div class="bar">
    <Icon name="terminal" size={16} />
    <span class="name">Terminal</span>
    <span class="state" data-state={vm.state}><span class="dot"></span>{vm.text || STATES[vm.state] || ''}</span>
    <button class="reset" title="Effacer la machine (fichiers, paquets installés) et repartir de l'image de base" onclick={reset}>
      <Icon name="reset" size={14} /> <span>Réinitialiser</span>
    </button>
    <button class="close" aria-label="Fermer le terminal" title="Fermer (la machine continue)" onclick={() => show(false)}><Icon name="close" size={16} /></button>
  </div>
  {#if vm.src}
    {#key vm.gen}
      <iframe src={vm.src} title="Espace de code" {@attach frame}></iframe>
    {/key}
  {:else}
    <div class="off">
      <p>La machine est éteinte. Ses fichiers sont gardés dans ce navigateur.</p>
      <button class="btn" onclick={() => start()}>Démarrer</button>
    </div>
  {/if}
</section>

<style>
  .drawer { position: relative; flex: none; z-index: 5; display: flex; flex-direction: column;
    background: #12142a; border-top: 1px solid #33375c; box-shadow: 0 -8px 24px rgba(0, 0, 0, .18); }
  .drawer[hidden] { display: none; }
  .grip { position: absolute; left: 0; right: 0; top: -4px; height: 9px; cursor: ns-resize; z-index: 1; touch-action: none; }
  .grip::after { content: ""; position: absolute; left: 50%; top: 3px; width: 40px; height: 4px; margin-left: -20px;
    border-radius: 2px; background: #a9adc4; opacity: 0; transition: opacity .15s; }
  .drawer:hover .grip::after, .dragging .grip::after, .grip:focus-visible::after { opacity: .6; }
  .grip:focus-visible { outline: none; }
  .dragging iframe { pointer-events: none; }
  .bar { display: flex; align-items: center; gap: 8px; height: 38px; padding: 0 6px 0 14px; flex: none;
    background: #1a1d3a; color: #f3f1ec; font-size: 13px; font-weight: 500; border-bottom: 1px solid #33375c; }
  .state { display: inline-flex; align-items: center; gap: 6px; min-width: 0; color: #a9adc4; font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: #5b6075; flex: none; }
  .state[data-state='booting'] .dot { background: #e5a823; animation: pulse 1s infinite alternate; }
  .state[data-state='ready'] .dot { background: #3fb950; }
  .state[data-state='error'] .dot { background: #f85149; }
  @keyframes pulse { to { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { .dot { animation: none !important; } }
  .bar button { display: inline-flex; align-items: center; justify-content: center; gap: 6px; height: 28px; border: 0; border-radius: 8px;
    background: transparent; color: #a9adc4; cursor: pointer; font: inherit; font-size: 12px; }
  .bar button:hover { background: #262a4d; color: #fff; }
  .bar button:focus-visible { outline: 2px solid #8f73ff; outline-offset: 1px; }
  .reset { margin-left: auto; padding: 0 8px; }
  .close { width: 28px; }
  iframe { flex: 1; width: 100%; min-height: 0; border: 0; display: block; }
  .off { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; color: #a9adc4; font-size: 14px; padding: 16px; text-align: center; }
  .off p { margin: 0; }
  @media (max-width: 640px) { .reset span { display: none; } }
</style>
