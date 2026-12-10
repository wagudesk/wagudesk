<script>
  // The code workspace's files, next to the terminal: a folder list and
  // CodeMirror 6 (loaded only when this opens, Terminal.svelte). It reads
  // and writes the machine's files through the frame, like the assistant's
  // vm_read / vm_write (frame.js, ops.js: ls, open, write). Text files up
  // to 2 MiB. Saving checks first that the file did not change meanwhile
  // (the assistant may have written it).
  import { onMount } from 'svelte'
  import { EditorView, basicSetup } from 'codemirror'
  import { keymap } from '@codemirror/view'
  import { Compartment, EditorState } from '@codemirror/state'
  import { LanguageDescription } from '@codemirror/language'
  import { languages } from '@codemirror/language-data'
  import { oneDark } from '@codemirror/theme-one-dark'
  import { vm, vmCall } from './vm.svelte.js'
  import Icon from './Icon.svelte'

  const HOME = '/home/user/work'
  let dir = $state(HOME)
  let entries = $state([])
  let file = $state(null) // { path, original }
  let dirty = $state(false)
  let error = $state('')
  let busy = $state(false)
  let host
  let view = null
  const lang = new Compartment()

  const join = (d, n) => (d === '/' ? '' : d) + '/' + n
  const parent = (d) => d.replace(/\/[^/]+$/, '') || '/'
  const size = (n) => n < 1024 ? `${n} o` : n < 1048576 ? `${Math.round(n / 1024)} Ko` : `${(n / 1048576).toFixed(1)} Mo`

  async function list(d = dir) {
    error = ''
    try { entries = await vmCall('ls', { path: d }); dir = d }
    catch (e) { error = e.message }
  }

  async function open(path) {
    if (dirty && !confirm('Les changements de ce fichier ne sont pas enregistrés. Les abandonner ?')) return
    busy = true; error = ''
    try {
      const text = await vmCall('open', { path })
      file = { path, original: text }
      view.setState(EditorState.create({ doc: text, extensions: extensions() }))
      dirty = false
      const desc = LanguageDescription.matchFilename(languages, path.split('/').pop())
      if (desc) desc.load().then((l) => { if (file?.path === path) view.dispatch({ effects: lang.reconfigure(l) }) }).catch(() => {})
    } catch (e) { error = `${path.split('/').pop()} : ${e.message}` }
    finally { busy = false }
  }

  async function save() {
    if (!file || busy) return
    busy = true; error = ''
    try {
      const now = await vmCall('open', { path: file.path }).catch(() => null)
      if (now !== null && now !== file.original && !confirm('Ce fichier a changé dans la machine depuis son ouverture (l\'assistant ?). L\'écraser avec votre version ?')) return
      const text = view.state.doc.toString()
      await vmCall('write', { path: file.path, content: text })
      file = { ...file, original: text }
      dirty = false
    } catch (e) { error = e.message }
    finally { busy = false }
  }

  async function reload() {
    if (!file) return
    const p = file.path
    dirty = false
    await open(p)
  }

  const extensions = () => [
    basicSetup,
    oneDark,
    lang.of([]),
    keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => { void save(); return true } }]),
    EditorView.updateListener.of((u) => { if (u.docChanged) dirty = u.state.doc.toString() !== file?.original }),
    EditorView.theme({ '&': { height: '100%', fontSize: '13px' }, '.cm-scroller': { fontFamily: 'var(--mono, ui-monospace, monospace)' } }),
  ]

  onMount(() => {
    view = new EditorView({ parent: host, extensions: extensions() })
    return () => view.destroy()
  })

  // The listing once the machine is ready (and again after a restart).
  $effect(() => { if (vm.state === 'ready') void list() })
</script>

<div class="ed">
  <nav class="files" aria-label="Fichiers de la machine">
    <div class="path" title={dir}>{dir}</div>
    {#if vm.state !== 'ready'}
      <p class="hint">{vm.src ? 'La machine démarre…' : 'La machine est éteinte.'}</p>
    {:else}
      <ul>
        {#if dir !== '/'}<li><button onclick={() => list(parent(dir))}><Icon name="folder" size={14} /> ..</button></li>{/if}
        {#each entries as e (e.name)}
          <li>
            <button class:on={file?.path === join(dir, e.name)} onclick={() => (e.dir ? list(join(dir, e.name)) : open(join(dir, e.name)))} title={e.name}>
              <Icon name={e.dir ? 'folder' : 'file'} size={14} /> <span class="n">{e.name}</span>
              {#if !e.dir}<span class="s">{size(e.size)}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </nav>
  <section class="main">
    <div class="bar">
      <span class="name" title={file?.path ?? ''}>{file ? file.path.replace(HOME + '/', '') : 'Aucun fichier ouvert'}{dirty ? ' •' : ''}</span>
      {#if error}<span class="err" role="alert">{error}</span>{/if}
      <button onclick={() => list()} disabled={vm.state !== 'ready'} title="Rafraîchir la liste">↻ Liste</button>
      <button onclick={reload} disabled={!file || busy} title="Relire le fichier depuis la machine">Relire</button>
      <button class="save" onclick={save} disabled={!file || !dirty || busy} title="Enregistrer (Ctrl+S)"><Icon name="save" size={14} /> Enregistrer</button>
    </div>
    <div class="cm" bind:this={host} class:hidden={!file}></div>
    {#if !file}<p class="hint center">Choisissez un fichier à gauche. Fichiers texte de 2 Mo au plus.</p>{/if}
  </section>
</div>

<style>
  .ed { position: absolute; inset: 0; display: grid; grid-template-columns: minmax(160px, 24%) 1fr; background: var(--wg-code-bg); color: var(--wg-code-text); font-size: 13px; }
  .files { border-right: 1px solid var(--wg-code-line); overflow: auto; min-width: 0; }
  .path { padding: 6px 10px; color: var(--wg-code-note); font: 12px var(--mono, monospace); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; direction: rtl; text-align: left; }
  ul { list-style: none; margin: 0; padding: 0 4px 8px; }
  li button { display: flex; align-items: center; gap: 6px; width: 100%; padding: 4px 6px; border: 0; border-radius: 6px; background: none; color: inherit; font: inherit; text-align: left; cursor: pointer; }
  li button:hover { background: var(--wg-surface); }
  li button.on { background: var(--wg-code-line); }
  .n { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--wg-faint); font-size: 11px; flex: none; }
  .main { display: flex; flex-direction: column; min-width: 0; min-height: 0; position: relative; }
  .bar { display: flex; align-items: center; gap: 6px; height: 34px; padding: 0 8px; border-bottom: 1px solid var(--wg-code-line); flex: none; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 12px var(--mono, monospace); color: var(--wg-text); }
  .err { color: var(--wg-error); font-size: 12px; max-width: 40%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar button { display: inline-flex; align-items: center; gap: 5px; height: 26px; padding: 0 8px; border: 0; border-radius: 7px; background: transparent; color: var(--wg-code-note); font: inherit; font-size: 12px; cursor: pointer; }
  .bar button:hover:not(:disabled) { background: var(--wg-surface); color: var(--wg-text); }
  .bar button:disabled { opacity: .45; cursor: default; }
  .save:not(:disabled) { color: var(--wg-accent-3); }
  .cm { flex: 1; min-height: 0; }
  .cm.hidden { display: none; }
  .hint { margin: 10px; color: var(--wg-faint); }
  .center { margin: auto; text-align: center; padding: 16px; }
  @media (max-width: 640px) { .ed { grid-template-columns: 1fr; grid-template-rows: 35% 1fr; } .files { border-right: 0; border-bottom: 1px solid var(--wg-code-line); } }
</style>
