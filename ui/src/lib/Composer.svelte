<script>
  // What the user writes: text (Enter sends, Shift+Enter a new line), images
  // (button, paste, drop), and Stop while the assistant answers.
  import Icon from './Icon.svelte'
  import Claw from './Claw.svelte'
  import { readImage, IMAGE_TYPES, IMAGES_MAX, IMAGE_MAX } from './api.js'

  let { running = false, waiting = false, images: allowImages = false, onsend, onstop, autofocus = false } = $props()
  let text = $state('')
  let images = $state([])
  let note = $state('')
  let area = $state()
  let file = $state()
  let dragging = $state(false)
  let claw = $state(null)
  const OLD = /iron\s?claw/i

  $effect(() => {
    const m = !claw && text.match(OLD)
    if (m) claw = { word: m[0] }
  })
  function grab() {
    text = text.replace(OLD, '').replace(/[ \t]{2,}/g, ' ')
  }

  const can = $derived(!running && (text.trim().length > 0 || images.length > 0))

  $effect(() => { if (autofocus) area?.focus() })
  $effect(() => {
    text
    if (!area) return
    area.style.height = 'auto'
    area.style.height = Math.min(area.scrollHeight, 240) + 'px'
  })

  async function add(files) {
    note = ''
    if (!allowImages) { note = "Le modèle de l'équipe ne voit pas les images."; return }
    for (const f of files) {
      if (!IMAGE_TYPES.includes(f.type)) { note = 'Images png, jpeg, webp ou gif seulement.'; continue }
      if (f.size > IMAGE_MAX) { note = `${f.name} : 5 Mo au plus.`; continue }
      if (images.length >= IMAGES_MAX) { note = '4 images au plus par message.'; break }
      images.push(await readImage(f))
    }
  }

  function send() {
    if (!can) return
    onsend?.({ text: text.trim(), images: images.map(({ mime, data, url }) => ({ mime, data, url })) })
    text = ''
    images = []
    note = ''
  }

  function onkeydown(e) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && !matchMedia('(pointer: coarse)').matches) {
      e.preventDefault()
      send()
    }
  }
  function onpaste(e) {
    const fs = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'))
    if (fs.length) { e.preventDefault(); add(fs) }
  }
  function ondrop(e) {
    e.preventDefault()
    dragging = false
    add([...(e.dataTransfer?.files ?? [])])
  }
</script>

{#if claw}<Claw target={area} word={claw.word} ongrab={grab} ondone={() => (claw = null)} />{/if}
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="composer" class:dragging ondragover={(e) => { e.preventDefault(); dragging = true }} ondragleave={() => (dragging = false)} {ondrop}>
  {#if waiting}<div class="hint">Répondez à la demande ci-dessus, ou écrivez un message pour la refuser.</div>{/if}
  {#if images.length}
    <div class="thumbs">
      {#each images as img, i}
        <div class="thumb">
          <img src={img.url} alt={img.name} />
          <button class="x" aria-label="Retirer l'image" onclick={() => images.splice(i, 1)}><Icon name="close" size={12} /></button>
        </div>
      {/each}
    </div>
  {/if}
  <div class="box">
    {#if allowImages}<button class="icon" aria-label="Joindre une image" title="Joindre une image" onclick={() => file.click()}><Icon name="image" /></button>{:else}<span class="pad"></span>{/if}
    <input bind:this={file} type="file" accept={IMAGE_TYPES.join(',')} multiple hidden onchange={(e) => { add([...e.currentTarget.files]); e.currentTarget.value = '' }} />
    <textarea bind:this={area} bind:value={text} rows="1" placeholder="Écrivez à Wagu…" aria-label="Message" {onkeydown} {onpaste}></textarea>
    {#if running}
      <button class="go stop" aria-label="Arrêter" title="Arrêter" onclick={() => onstop?.()}><Icon name="stop" size={16} /></button>
    {:else}
      <button class="go" aria-label="Envoyer" title="Envoyer" disabled={!can} onclick={send}><Icon name="send" size={18} /></button>
    {/if}
  </div>
  {#if note}<div class="note">{note}</div>{/if}
</div>

<style>
  .composer { position: relative; }
  .pad { width: 4px; flex: none; }
  .box { display: flex; align-items: flex-end; gap: 6px; padding: 8px; background: var(--surface); border: 1px solid var(--line); border-radius: 16px; box-shadow: var(--shadow); }
  .box:focus-within { border-color: color-mix(in srgb, var(--accent) 55%, var(--line)); }
  .dragging .box { border-color: var(--accent); border-style: dashed; }
  textarea { flex: 1; min-height: 34px; max-height: 240px; padding: 7px 4px; border: 0; outline: 0; resize: none; background: transparent; color: var(--ink); font: 15px/1.45 var(--sans); }
  textarea::placeholder { color: var(--faint); }
  .go { display: inline-flex; align-items: center; justify-content: center; width: 34px; height: 34px; border: 0; border-radius: 10px; background: var(--accent); color: var(--on-accent); cursor: pointer; flex: none; }
  .go:disabled { background: var(--sand-2); color: var(--faint); cursor: default; }
  .go.stop { background: var(--ink); color: var(--paper); }
  .thumbs { display: flex; gap: 8px; margin-bottom: 8px; flex-wrap: wrap; }
  .thumb { position: relative; }
  .thumb img { width: 64px; height: 64px; object-fit: cover; border-radius: 10px; border: 1px solid var(--line); display: block; }
  .x { position: absolute; top: -6px; right: -6px; width: 20px; height: 20px; border-radius: 50%; border: 0; background: var(--ink); color: var(--paper); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; }
  .hint { margin: 0 4px 8px; font-size: 13px; color: var(--accent); }
  .note { margin: 6px 4px 0; font-size: 13px; color: var(--danger); }
</style>
