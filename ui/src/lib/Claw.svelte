<script>
  // Someone writes the old name. A small crab hears it, comes over,
  // takes the word back and leaves with it. (No one asked for this.)
  let { target, word, ongrab, ondone } = $props()
  let crab = $state()
  let label = $state()
  let snap = $state(false)
  let bye = $state(false)

  $effect(() => {
    if (!crab || !label || !target) return
    const r = target.getBoundingClientRect()
    const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches
    const y = Math.max(8, r.top - 54)
    const x = Math.min(innerWidth - 120, r.left + r.width * 0.55)
    label.style.left = `${x - 8}px`
    label.style.top = `${y + 6}px`
    const off = innerWidth + 60
    let alive = true
    const wait = (ms) => new Promise((ok) => setTimeout(ok, ms))
    ;(async () => {
      if (reduce) {
        ongrab?.()
        bye = true
        await wait(2600)
        if (alive) ondone?.()
        return
      }
      crab.style.top = `${y}px`
      const walk = (from, to, ms) => crab.animate([{ transform: `translateX(${from}px)` }, { transform: `translateX(${to}px)` }], { duration: ms, easing: 'cubic-bezier(.4,0,.3,1)', fill: 'forwards' }).finished
      await walk(off, x + 40, 1100)
      if (!alive) return
      snap = true
      await wait(180)
      ongrab?.()
      await wait(320)
      snap = false
      label.classList.add('held')
      const carry = label.animate([{ transform: 'translateX(0)' }, { transform: `translateX(${off - x + 120}px)` }], { duration: 1300, easing: 'cubic-bezier(.5,0,.8,.6)', fill: 'forwards' })
      await Promise.all([walk(x + 40, off + 120, 1300), carry.finished])
      if (!alive) return
      bye = true
      await wait(2400)
      if (alive) ondone?.()
    })()
    return () => { alive = false }
  })
</script>

<div class="stage" aria-hidden="true">
  <span class="word" bind:this={label}>{word}</span>
  <div class="crab" class:snap bind:this={crab}>
    <svg viewBox="0 0 64 44" width="64" height="44">
      <g class="legs" stroke="#b8402e" stroke-width="2.5" stroke-linecap="round" fill="none">
        <path d="M18 28 l-9 6 M20 31 l-7 8 M44 28 l9 6 M42 31 l7 8" />
      </g>
      <g class="claw l"><path d="M14 20 q-10 -4 -10 -12 q6 2 8 6 q-2 -8 4 -10 q2 8 -2 16z" fill="#e5533d" /></g>
      <g class="claw r"><path d="M50 20 q10 -4 10 -12 q-6 2 -8 6 q2 -8 -4 -10 q-2 8 2 16z" fill="#e5533d" /></g>
      <ellipse cx="32" cy="26" rx="17" ry="11" fill="#e5533d" />
      <ellipse cx="32" cy="23" rx="12" ry="5" fill="#f07a63" opacity=".55" />
      <g stroke="#b8402e" stroke-width="2" stroke-linecap="round"><path d="M27 16 v-5 M37 16 v-5" /></g>
      <circle cx="27" cy="10" r="3" fill="#fff" /><circle cx="37" cy="10" r="3" fill="#fff" />
      <circle cx="27.6" cy="10.4" r="1.4" fill="#111" /><circle cx="37.6" cy="10.4" r="1.4" fill="#111" />
    </svg>
  </div>
  {#if bye}<div class="bye">IronClaw est reparti avec son nom. Bon vent, petit crabe. 🦀</div>{/if}
</div>

<style>
  .stage { position: fixed; inset: 0; pointer-events: none; z-index: 60; overflow: hidden; }
  .crab { position: fixed; left: 0; top: -100px; will-change: transform; }
  .crab svg { display: block; animation: bob .22s ease-in-out infinite alternate; }
  .crab .legs { animation: scuttle .14s linear infinite alternate; transform-origin: 32px 30px; }
  .crab .claw { transform-box: fill-box; transition: transform .12s; }
  .crab .claw.l { transform-origin: 100% 100%; }
  .crab .claw.r { transform-origin: 0% 100%; }
  .crab.snap .claw.l { transform: rotate(-28deg); }
  .crab.snap .claw.r { transform: rotate(28deg); }
  .word {
    position: fixed; padding: 2px 8px; border-radius: 6px; font-weight: 600; font-size: 14px;
    color: var(--wg-text, #e6eaf4); background: var(--wg-surface-2, #2b3552); border: 1px solid var(--wg-line-2, #3b476e);
    opacity: 0; transition: opacity .2s; white-space: nowrap;
  }
  .word:global(.held) { opacity: 1; }
  .bye {
    position: fixed; left: 50%; bottom: 110px; transform: translateX(-50%); max-width: calc(100vw - 32px);
    padding: 8px 14px; border-radius: 10px; font-size: 13px; text-align: center;
    color: var(--wg-text, #e6eaf4); background: var(--wg-surface, #151b29); border: 1px solid var(--wg-line, #202942);
    animation: fade 2.4s ease forwards;
  }
  @keyframes bob { from { transform: translateY(0); } to { transform: translateY(-2px); } }
  @keyframes scuttle { from { transform: skewX(-8deg); } to { transform: skewX(8deg); } }
  @keyframes fade { 0% { opacity: 0; } 12%, 80% { opacity: 1; } 100% { opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .crab { display: none; } }
</style>
