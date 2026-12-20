<script>
  // What the user writes: text (Enter sends, Shift+Enter a new line), images
  // and other files (button, paste, drop), and Stop while the assistant
  // answers. Sent while it answers: read at its next step ("maintenant").
  import { onDestroy, untrack } from 'svelte'
  import Icon from './Icon.svelte'
  import Claw from './Claw.svelte'
  import { readImage, size, IMAGE_TYPES, IMAGES_MAX, IMAGE_MAX, FILES_MAX } from './api.js'
  import { canRecord, record, transcribe } from './voice.js'

  // voice: dictation (docs/BACKLOG.md 20): a note recorded here, or an
  // audio file, becomes text in the field, to read and send by hand.
  // draft: what the phone shared ({text, files}, device.js), put in the
  // input once, never sent by itself; or a message that did not go (no
  // network: {text, images, files, id}), given back to send again; sent
  // unchanged, it keeps its id so the agent drops a copy it already has.
  let { running = false, waiting = false, images: allowImages = false, files: allowFiles = false, fileMax = 20 << 20, voice = false, draft = null, onsend, onstop, autofocus = false } = $props()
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
  let resend = null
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

  // Dictation: the recording (or null), its seconds, the transcription
  // under way, and whether the field holds a transcription to read.
  let rec = $state(null)
  let secs = $state(0)
  let hearing = $state(false)
  let dictated = $state(false)
  const mic = $derived(voice && canRecord())
  const clock = $derived(`${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`)

  const can = $derived((text.trim().length > 0 || images.length > 0 || files.length > 0) && !rec && !hearing)
  const attach = $derived(allowImages || allowFiles || voice)

  async function listen() {
    note = ''
    try {
      secs = 0
      rec = await record((s) => (secs = s))
    } catch {
      rec = null
      note = "Micro indisponible : autorisez-le pour cette page, ou écrivez le message."
    }
  }
  function drop() {
    rec?.cancel()
    rec = null
  }
  async function stop() {
    const r = rec
    rec = null
    if (!r) return
    hearing = true
    hear(await r.stop())
  }
  // Leaving the page while recording: the microphone is let go.
  onDestroy(() => rec?.cancel())
  // The text goes into the field, after what is there; nothing is sent.
  async function hear(blob) {
    note = ''
    hearing = true
    try {
      const t = (await transcribe(blob)).trim()
      if (!t) { note = "Rien d'audible dans l'enregistrement."; return }
      text = text.trim() ? `${text.trimEnd()} ${t}` : t
      dictated = true
      area?.focus()
    } catch (e) {
      note = e?.message ? `Transcription impossible : ${e.message}` : 'Transcription impossible.'
    } finally {
      hearing = false
    }
  }

  $effect(() => { if (autofocus) area?.focus() })
  $effect(() => {
    if (!draft || draft === drafted) return
    drafted = draft
    untrack(() => {
      if (draft.text) text = text.trim() ? `${draft.text}\n${text}` : draft.text
      if (draft.images?.length) images.push(...draft.images)
      if (draft.files?.length) add(draft.files)
      resend = draft.id ? { id: draft.id, text: draft.text ?? '', images: draft.images?.length ?? 0, files: draft.files?.length ?? 0 } : null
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
      // A voice note: transcribed into the field, not attached.
      if (voice && f.type.startsWith('audio/')) { if (!hearing && !rec) hear(f); continue }
      if (!allowImages && !allowFiles) { note = 'Notes vocales seulement.'; continue }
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
    const same = resend && resend.text === text.trim() && resend.images === images.length && resend.files === files.length
    onsend?.({ id: same ? resend.id : undefined, text: text.trim(), images: images.map(({ mime, data, url, name }) => ({ mime, data, url, name })), files: [...files] })
    resend = null
    text = ''
    images = []
    files = []
    note = ''
    dictated = false
  }

  function onkeydown(e) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && !matchMedia('(pointer: coarse)').matches) {
      e.preventDefault()
      send()
    }
  }
  function onpaste(e) {
    const fs = [...(e.clipboardData?.files ?? [])].filter((f) => allowFiles || f.type.startsWith('image/') || (voice && f.type.startsWith('audio/')))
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
  {#if rec}
    <div class="voice rec" role="status"><span class="dot"></span>Enregistrement {clock}
      <button class="vbtn main" onclick={stop}>Arrêter et transcrire</button><button class="vbtn" onclick={drop}>Annuler</button>
      <span class="keep">L'audio part au modèle de l'équipe pour être transcrit, puis il est effacé : il n'est gardé nulle part. Rien n'est envoyé dans la conversation avant vous.</span></div>
  {:else if hearing}
    <div class="voice" role="status">Transcription en cours…</div>
  {:else if dictated && text.trim()}
    <div class="voice done">Transcription à relire : corrigez-la si besoin, puis envoyez. Elle ne vaut pas confirmation d'une action. L'audio n'a pas été gardé.</div>
  {/if}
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
      <button class="icon" aria-label={allowFiles ? 'Joindre un fichier' : allowImages ? 'Joindre une image' : 'Joindre une note vocale'} title={allowFiles ? 'Joindre un fichier ou une image' : allowImages ? 'Joindre une image' : 'Joindre une note vocale (transcrite)'} onclick={() => file.click()}><Icon name={allowFiles || !allowImages ? 'clip' : 'image'} /></button>
    {:else}<span class="pad"></span>{/if}
    {#if attach && touch}
      <button class="icon" aria-label="Prendre une photo" title="Prendre une photo" onclick={() => camera.click()}><Icon name="camera" /></button>
      <input bind:this={camera} type="file" accept="image/*" capture="environment" hidden onchange={(e) => { add([...e.currentTarget.files]); e.currentTarget.value = '' }} />
    {/if}
    <input bind:this={file} type="file" accept={allowFiles ? undefined : [...(allowImages ? IMAGE_TYPES : []), ...(voice ? ['audio/*'] : [])].join(',')} multiple hidden onchange={(e) => { add([...e.currentTarget.files]); e.currentTarget.value = '' }} />
    <textarea bind:this={area} bind:value={text} rows="1" placeholder={running ? 'Ajoutez une précision…' : 'Écrivez à Wagu…'} aria-label="Message" {onkeydown} {onpaste}></textarea>
    {#if mic}
      <button class="icon mic" class:on={!!rec} disabled={hearing} aria-label={rec ? 'Arrêter et transcrire' : 'Dicter un message'} title={rec ? 'Arrêter et transcrire' : 'Dicter un message (transcrit dans le champ, à relire avant envoi)'} onclick={() => (rec ? stop() : listen())}><Icon name="mic" /></button>
    {/if}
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
  .mic.on { background: var(--wg-error); color: var(--wg-bg); }
  .voice { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; margin: 0 4px 8px; font-size: 13px; color: var(--accent-text); }
  .voice.rec { color: var(--wg-text); }
  .voice .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--wg-error); animation: blink 1s infinite; }
  .voice .keep { flex-basis: 100%; color: var(--faint); font-size: 12px; }
  .vbtn { padding: 3px 10px; border: 1px solid var(--wg-line-2); border-radius: 8px; background: var(--wg-surface); color: var(--wg-text); font: inherit; cursor: pointer; }
  .vbtn.main { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
  @keyframes blink { 50% { opacity: .3; } }
  @media (prefers-reduced-motion: reduce) { .voice .dot { animation: none; } }
</style>
