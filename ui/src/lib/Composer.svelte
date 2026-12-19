<script>
  // What the user writes: text (Enter sends, Shift+Enter a new line), images
  // and other files (button, paste, drop), and Stop while the assistant
  // answers. Sent while it answers: read at its next step ("maintenant").
  import { untrack } from 'svelte'
  import Icon from './Icon.svelte'
  import Claw from './Claw.svelte'
  import { readImage, size, IMAGE_TYPES, IMAGES_MAX, IMAGE_MAX, FILES_MAX } from './api.js'

  // draft: what the phone shared ({text, files}, device.js), put in the
  // input once, never sent by itself.
  let { running = false, waiting = false, images: allowImages = false, files: allowFiles = false, fileMax = 20 << 20, draft = null, onsend, onstop, autofocus = false } = $props()
  let text = $state('')
  let images = $state([])
  let files = $state([])
  let note = $state('')
  let area = $state()
  let file = $state()
  let camera = $state()
  // A phone: a button for its camera (asked by the phone when pressed, never
  // before; refused, the rest works as before).
  const touch = typeof matchMedia !== 'undefined' && matchMedia('(pointer: coarse)').matches
  let drafted = null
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

  const can = $derived(text.trim().length > 0 || images.length > 0 || files.length > 0)
  const attach = $derived(allowImages || allowFiles)

  $effect(() => { if (autofocus) area?.focus() })
  $effect(() => {
    if (!draft || draft === drafted) return
    drafted = draft
    untrack(() => {
      if (draft.text) text = draft.text
      if (draft.files?.length) add(draft.files)
    })
  })
  $effect(() => {
    text
    if (!area) return
    area.style.height = 'auto'
    area.style.height = Math.min(area.scrollHeight, 240) + 'px'
  })

  // An image goes to the model as an image when it can; anything else (or
  // an image beyond that) as a file kept with the conversation.
  async function add(list) {
    note = ''
    if (!attach) { note = "Le modèle de l'équipe ne voit pas les images."; return }
    for (const f of list) {
      if (allowImages && IMAGE_TYPES.includes(f.type) && f.size <= IMAGE_MAX && images.length < IMAGES_MAX) { images.push(await readImage(f)); continue }
      if (!allowFiles) {
        note = !IMAGE_TYPES.includes(f.type) ? 'Images png, jpeg, webp ou gif seulement.' : f.size > IMAGE_MAX ? `${f.name} : 5 Mo au plus.` : '4 images au plus par message.'
        continue
      }
      if (f.size > fileMax) { note = `${f.name} : ${size(fileMax)} au plus.`; continue }
      if (f.size === 0) { note = `${f.name} est vide.`; continue }
      if (files.length >= FILES_MAX) { note = `${FILES_MAX} fichiers au plus par message.`; break }
      files.push({ file: f, name: f.name, mime: f.type || 'application/octet-stream', size: f.size })
    }
  }

  function send() {
    if (!can) return
    onsend?.({ text: text.trim(), images: images.map(({ mime, data, url }) => ({ mime, data, url })), files: [...files] })
    text = ''
    images = []
    files = []
    note = ''
  }

  function onkeydown(e) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && !matchMedia('(pointer: coarse)').matches) {
      e.preventDefault()
      send()
    }
  }
  function onpaste(e) {
    const fs = [...(e.clipboardData?.files ?? [])].filter((f) => allowFiles || f.type.startsWith('image/'))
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
  {#if running && can}<div class="hint">Il part maintenant : Wagu le lira à sa prochaine étape, sans attendre la fin de sa réponse.</div>{/if}
  {#if images.length || files.length}
    <div class="thumbs">
      {#each images as img, i}
        <div class="thumb">
          <img src={img.url} alt={img.name} />
          <button class="x" aria-label="Retirer l'image" onclick={() => images.splice(i, 1)}><Icon name="close" size={12} /></button>
        </div>
      {/each}
      {#each files as f, i}
        <div class="thumb chip" title={f.name}>
          <Icon name="file" size={16} /><span class="fname">{f.name}</span><span class="fsize">{size(f.size)}</span>
          <button class="x" aria-label="Retirer le fichier" onclick={() => files.splice(i, 1)}><Icon name="close" size={12} /></button>
        </div>
      {/each}
    </div>
  {/if}
  <div class="box">
    {#if attach}
      <button class="icon" aria-label={allowFiles ? 'Joindre un fichier' : 'Joindre une image'} title={allowFiles ? 'Joindre un fichier ou une image' : 'Joindre une image'} onclick={() => file.click()}><Icon name={allowFiles ? 'clip' : 'image'} /></button>
    {:else}<span class="pad"></span>{/if}
    {#if attach && touch}
      <button class="icon" aria-label="Prendre une photo" title="Prendre une photo" onclick={() => camera.click()}><Icon name="camera" /></button>
      <input bind:this={camera} type="file" accept="image/*" capture="environment" hidden onchange={(e) => { add([...e.currentTarget.files]); e.currentTarget.value = '' }} />
    {/if}
    <input bind:this={file} type="file" accept={allowFiles ? undefined : IMAGE_TYPES.join(',')} multiple hidden onchange={(e) => { add([...e.currentTarget.files]); e.currentTarget.value = '' }} />
    <textarea bind:this={area} bind:value={text} rows="1" placeholder={running ? 'Ajoutez une précision…' : 'Écrivez à Wagu…'} aria-label="Message" {onkeydown} {onpaste}></textarea>
    {#if running}
      <button class="go stop" aria-label="Arrêter" title="Arrêter" onclick={() => onstop?.()}><Icon name="stop" size={16} /></button>
    {/if}
    {#if !running || can}
      <button class="go" aria-label={running ? 'Envoyer maintenant' : 'Envoyer'} title={running ? 'Envoyer maintenant (lu à la prochaine étape)' : 'Envoyer'} disabled={!can} onclick={send}><Icon name="send" size={18} /></button>
    {/if}
  </div>
  {#if note}<div class="note">{note}</div>{/if}
</div>

<style>
  .composer { position: relative; }
  .pad { width: 4px; flex: none; }
  .box .icon { width: 29px; height: 29px; border-radius: 50%; }
  .box { display: flex; align-items: flex-end; gap: 6px; padding: 12px 13px 12px 17px; background: var(--wg-surface); border: 1px solid var(--wg-line-2); border-radius: 13px; }
  .box:focus-within { border-color: var(--wg-accent-3); }
  .dragging .box { border-color: var(--accent); border-style: dashed; }
  textarea { flex: 1; min-height: 29px; max-height: 240px; padding: 5px 2px; border: 0; outline: 0; resize: none; background: transparent; color: var(--wg-text); font: 13.5px/1.55 var(--sans); }
  textarea::placeholder { color: var(--wg-placeholder); }
  .go { display: inline-flex; align-items: center; justify-content: center; width: 29px; height: 29px; border: 0; border-radius: 50%; background: var(--accent); color: var(--on-accent); cursor: pointer; flex: none; }
  .go:disabled { background: var(--wg-surface-2); color: var(--wg-faint); cursor: default; }
  .go.stop { background: var(--wg-text); color: var(--wg-bg); }
  .thumbs { display: flex; gap: 8px; margin-bottom: 8px; flex-wrap: wrap; }
  .thumb { position: relative; }
  .thumb img { width: 64px; height: 64px; object-fit: cover; border-radius: 10px; border: 1px solid var(--line); display: block; }
  .chip { display: flex; align-items: center; gap: 6px; height: 40px; max-width: min(260px, 100%); padding: 0 12px 0 10px; border: 1px solid var(--line); border-radius: 10px; background: var(--sand); color: var(--muted); font-size: 13px; }
  .fname { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); }
  .fsize { flex: none; color: var(--faint); font-size: 12px; }
  .x { position: absolute; top: -6px; right: -6px; width: 20px; height: 20px; border-radius: 50%; border: 0; background: var(--ink); color: var(--paper); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; }
  .hint { margin: 0 4px 8px; font-size: 13px; color: var(--accent-text); }
  .note { margin: 6px 4px 0; font-size: 13px; color: var(--wg-error); }
</style>
