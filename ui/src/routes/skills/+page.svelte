<script>
  // « Skills » (agent/src/skill_catalog.rs, docs/BACKLOG.md 15): wagudesk's
  // catalogue of verified skills, and (when the team has it) the import of a
  // third-party SKILL.md. Every version is shown in full before anything is
  // written; the write goes through the memory: yours at once, the team's
  // at once from an admin, else as your proposal an admin accepts in
  // « Mémoire ». A skill is text: no right, no call at its installation.
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import { base } from '#lib/base.js'
  import Icon from '#lib/Icon.svelte'
  import Markdown from '#lib/Markdown.svelte'

  let data = $state(null)
  let error = $state('')
  // Per catalogue skill: open, the chosen version, the exact text shown, busy, its message.
  let open = $state({})
  let chosen = $state({})
  let raw = $state({})
  let busy = $state('')
  let done = $state({})
  let fail = $state({})
  // The import: the text, its review, the exact text shown, the outcome.
  let text = $state('')
  let review = $state(null)
  let reviewing = $state(false)
  let showRaw = $state(false)
  let imported = $state('')
  let importFail = $state('')

  const body = (t) => t.replace(/^---\n[\s\S]*?\n---\n/, '').trim()
  const cmp = (a, b) => {
    const x = String(a).split('.').map(Number), y = String(b).split('.').map(Number)
    for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0)
    return 0
  }

  async function load() {
    try { data = await api.skills() } catch (e) { error = e.status === 404 ? "Le catalogue de skills n'est pas activé pour cette équipe : à demander à l'opérateur wagudesk." : e.message }
  }
  onMount(load)

  const WHERE = { team: "l'équipe", me: 'vous' }
  function where(st, scope) {
    // A member's proposal for the team, waiting for an admin.
    const p = scope === 'team' && st.proposed ? ` · votre proposition${st.proposed.version ? ` (version ${st.proposed.version})` : ''} attend l'accord d'une admin (Mémoire › Propositions)` : ''
    if (st.state === 'absent') return `Pas installé pour ${WHERE[scope]}${p}`
    if (st.state === 'other') return `Un autre skill porte ce nom pour ${WHERE[scope]} : il n'est pas remplacé d'ici${p}`
    return `Version ${st.version} installée pour ${WHERE[scope]}${st.modified ? ', modifiée depuis' : ''}${p}`
  }

  // The button of one scope for one version (null: nothing to do there).
  function action(st, scope, v) {
    if (st.state === 'other') return null
    if (scope === 'team' && st.proposed) return st.proposed.version === v ? null : `Proposer plutôt la version ${v}`
    const who = scope === 'team' ? "l'équipe" : 'moi'
    const verb = scope === 'team' && !data.admin ? 'Proposer' : null
    if (st.state === 'absent') return verb ? `Proposer à l'équipe` : `Installer pour ${who}`
    if (st.version === v && !st.modified) return null
    const c = cmp(v, st.version)
    if (verb) return c < 0 ? `Proposer le retour à ${v}` : c > 0 ? `Proposer la mise à jour ${v}` : `Proposer de rétablir ${v}`
    return c < 0 ? `Revenir à ${v} pour ${who}` : c > 0 ? `Mettre à jour vers ${v} pour ${who}` : `Rétablir ${v} pour ${who}`
  }

  function outcome(r) {
    if (r.status === 'proposed') return "Proposé à l'équipe : il s'appliquera quand une admin l'aura accepté (Mémoire › Propositions)."
    return r.scope === 'team' ? "Installé dans la mémoire de l'équipe : l'assistant le suivra à partir du prochain message." : "Installé dans votre mémoire : l'assistant le suivra à partir du prochain message."
  }

  async function install(s, scope) {
    const v = chosen[s.id] ?? s.latest
    busy = `${s.id}:${scope}`
    fail = { ...fail, [s.id]: '' }
    done = { ...done, [s.id]: '' }
    try {
      const r = await api.skillInstall(s.id, v, scope, s[scope].hash)
      done = { ...done, [s.id]: outcome(r) }
      await load()
    } catch (e) { fail = { ...fail, [s.id]: e.message } } finally { busy = '' }
  }

  async function check() {
    reviewing = true
    importFail = ''
    imported = ''
    try { review = await api.skillReview(text) } catch (e) { importFail = tooLong(e); review = null } finally { reviewing = false }
  }

  async function doImport(scope) {
    busy = `import:${scope}`
    importFail = ''
    try {
      const r = await api.skillImport(text, scope, review[scope].hash)
      imported = outcome(r)
      review = await api.skillReview(text).catch(() => null)
    } catch (e) { importFail = tooLong(e) } finally { busy = '' }
  }

  // The server's body limit (413) said as the review says it.
  const tooLong = (e) => (e.status === 413 ? 'Trop long : 32 Kio au plus (seul SKILL.md entre, sans ses fichiers annexes).' : e.message)

  function importLabel(st, scope) {
    if (st.state === 'other') return null
    if (scope === 'team' && st.proposed) return 'Remplacer ma proposition'
    const replace = st.state === 'installed'
    if (scope === 'team') return data.admin ? (replace ? "Remplacer l'import de l'équipe" : "Installer pour l'équipe") : (replace ? "Proposer le remplacement" : "Proposer à l'équipe")
    return replace ? 'Remplacer mon import' : 'Installer pour moi'
  }

  async function pick(e) {
    // Kept before the await (currentTarget is null after it), emptied so
    // that the same file chosen again is read again.
    const input = e.currentTarget
    const f = input.files?.[0]
    input.value = ''
    if (!f) return
    importFail = ''
    imported = ''
    review = null
    if (f.size > 64 * 1024) { importFail = 'Ce fichier est trop grand pour un SKILL.md.'; return }
    text = await f.text()
  }
</script>

<div class="page">
  <div class="col">
    <h1><Icon name="spark" size={22} /> Skills</h1>
    <p class="lead">Des méthodes prêtes à l'emploi, que l'assistant suit quand elles servent. Un skill n'est que du texte : il ne donne aucun droit à l'assistant, rien n'est appelé ni exécuté à son installation, et les confirmations restent les mêmes. Vous lisez chaque version en entier avant de l'installer ; aucune mise à jour ne s'applique toute seule.</p>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      <section>
        <h2>Catalogue wagudesk</h2>
        <p class="muted">{data.admin ? "Pour l'équipe : installé tout de suite, toute l'équipe le verra." : "Pour l'équipe : votre proposition, qu'une admin accepte dans Mémoire › Propositions."} Chaque installation reste dans l'historique de <a href="{base}/memoire?scope=team">Mémoire</a>.</p>
        <ul>
          {#each data.skills as s (s.id)}
            {@const v = s.versions.find((x) => x.version === (chosen[s.id] ?? s.latest))}
            {@const newer = ['team', 'me'].filter((k) => s[k].state === 'installed' && cmp(s.latest, s[k].version) > 0)}
            <li class="skill" data-id={s.id}>
              <div class="what">
                <span class="name">{s.name}{#if newer.length}<span class="new">Version {s.latest} disponible</span>{/if}</span>
                <span class="by">Par {s.author} · version {s.latest} · <code>{s.path}</code></span>
                <span class="desc">{s.description}</span>
                <span class="st" data-scope="team">{where(s.team, 'team')}</span>
                <span class="st" data-scope="me">{where(s.me, 'me')}</span>
              </div>
              <button class="btn ghost small" aria-expanded={!!open[s.id]} onclick={() => (open = { ...open, [s.id]: !open[s.id] })}>{open[s.id] ? 'Fermer' : 'Lire et installer'}</button>
              {#if open[s.id]}
                <div class="detail">
                  <label class="ver">Version
                    <select value={chosen[s.id] ?? s.latest} onchange={(e) => (chosen = { ...chosen, [s.id]: e.currentTarget.value })}>
                      {#each [...s.versions].reverse() as x (x.version)}<option value={x.version}>{x.version} · {x.date}{x.version === s.latest ? ' (la plus récente)' : ''}</option>{/each}
                    </select>
                  </label>
                  <p class="changes"><strong>Ce qui change :</strong> {v.changes}</p>
                  <div class="asks"><strong>Ce qu'il demande</strong><ul>{#each v.asks as a}<li>{a}</li>{/each}</ul></div>
                  <div class="text"><Markdown text={body(v.content)} /></div>
                  <button class="link" onclick={() => (raw = { ...raw, [s.id]: !raw[s.id] })}>{raw[s.id] ? 'Masquer le texte exact' : 'Voir le texte exact qui sera écrit'}</button>
                  {#if raw[s.id]}<pre class="raw">{v.content}</pre>{/if}
                  <div class="actions">
                    {#each ['team', 'me'] as scope}
                      {@const label = action(s[scope], scope, v.version)}
                      {#if label}
                        <button class="btn {scope === 'me' ? 'ghost' : ''}" disabled={!!busy} onclick={() => install(s, scope)}><Icon name={scope === 'team' ? 'users' : 'save'} size={15} /> {busy === `${s.id}:${scope}` ? 'Enregistrement…' : label}</button>
                      {/if}
                    {/each}
                  </div>
                  {#if s.team.modified || s.me.modified}<p class="hint">Une version modifiée depuis son installation serait remplacée par celle-ci ; l'ancienne reste dans l'historique de Mémoire.</p>{/if}
                </div>
              {/if}
              {#if done[s.id]}<p class="ok"><Icon name="check" size={15} /> {done[s.id]}</p>{/if}
              {#if fail[s.id]}<p class="err"><Icon name="alert" size={14} /> {fail[s.id]}</p>{/if}
            </li>
          {:else}
            <li class="none">Le catalogue est vide pour l'instant.</li>
          {/each}
        </ul>
      </section>

      {#if data.mode === 'import'}
        <section class="import">
          <h2>Importer un skill</h2>
          <p class="muted">Collez le contenu d'un fichier <code>SKILL.md</code> trouvé ailleurs (un en-tête <code>name</code> et <code>description</code>, puis la méthode). Il est relu avant d'entrer : refusé s'il contient un secret, du texte caché ou une consigne dangereuse. Seul le texte entre : ni scripts, ni fichiers annexes, ni droits (<code>allowed-tools</code> est ignoré).</p>
          <textarea bind:value={text} oninput={() => { review = null; imported = '' }} rows="12" placeholder={'---\nname: …\ndescription: …\n---\n\n## Étapes\n…'} aria-label="Contenu du SKILL.md" spellcheck="false"></textarea>
          <div class="actions">
            <button class="btn" disabled={reviewing || !text.trim()} onclick={check}><Icon name="search" size={15} /> {reviewing ? 'Relecture…' : 'Relire'}</button>
            <label class="btn ghost file"><Icon name="file" size={15} /> Ouvrir un fichier<input type="file" accept=".md,text/markdown,text/plain" onchange={pick} /></label>
          </div>
          {#if review}
            <div class="review" data-ok={review.ok}>
              {#if !review.ok}
                <p class="refused-title"><Icon name="alert" size={15} /> Ce skill ne peut pas entrer</p>
                <ul class="refused">{#each review.refused as r}<li>{r}</li>{/each}</ul>
                <p class="hint">Corrigez le texte ci-dessus puis relisez-le.</p>
              {:else}
                <strong class="title">{review.name}</strong>
                <span class="by">{review.description}</span>
                <span class="by"><code>{review.path}</code>{#if review.version} · version {review.version}{/if}</span>
                <div class="asks"><strong>Ce qu'il demande</strong><ul>{#each review.asks as a}<li>{a}</li>{/each}</ul></div>
                {#if review.ignored.length}<div class="asks"><strong>Laissé de côté</strong><ul>{#each review.ignored as a}<li>{a}</li>{/each}</ul></div>{/if}
                {#if review.warnings.length}<div class="asks warn"><strong>À vérifier</strong><ul>{#each review.warnings as a}<li>{a}</li>{/each}</ul></div>{/if}
                <div class="text"><Markdown text={body(review.content)} /></div>
                <button class="link" onclick={() => (showRaw = !showRaw)}>{showRaw ? 'Masquer le texte exact' : 'Voir le texte exact qui sera écrit'}</button>
                {#if showRaw}<pre class="raw">{review.content}</pre>{/if}
                <p class="st">{where({ ...review.team, version: review.team.version ?? 'importée' }, 'team')}</p>
                <p class="st">{where({ ...review.me, version: review.me.version ?? 'importée' }, 'me')}</p>
                <div class="actions">
                  {#each ['team', 'me'] as scope}
                    {@const label = importLabel(review[scope], scope)}
                    {#if label}<button class="btn {scope === 'me' ? 'ghost' : ''}" disabled={!!busy} onclick={() => doImport(scope)}><Icon name={scope === 'team' ? 'users' : 'save'} size={15} /> {busy === `import:${scope}` ? 'Enregistrement…' : label}</button>{/if}
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
          {#if imported}<p class="ok"><Icon name="check" size={15} /> {imported}</p>{/if}
          {#if importFail}<p class="err"><Icon name="alert" size={14} /> {importFail}</p>{/if}
        </section>
      {/if}
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 780px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 4px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  section { margin-bottom: 30px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .muted a { color: var(--accent-text); }
  ul { list-style: none; padding: 0; margin: 0; }
  section > ul { border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  li.skill { display: flex; flex-wrap: wrap; align-items: flex-start; gap: 8px 12px; padding: 12px; border-top: 1px solid var(--line); font-size: 14px; }
  li.skill:first-child { border-top: 0; }
  li.none { padding: 12px; color: var(--faint); }
  .what { display: flex; flex-direction: column; gap: 2px; flex: 1 1 300px; min-width: 0; }
  .name { font-weight: 600; display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .new { font-size: 11.5px; font-weight: 600; color: var(--accent-text); background: var(--accent-soft); border-radius: 6px; padding: 1px 7px; }
  .by, .desc { font-size: 12.5px; color: var(--muted); overflow-wrap: anywhere; }
  .st { font-size: 12.5px; color: var(--faint); margin: 0; }
  code { font: 12px var(--mono); }
  .detail { flex: 1 1 100%; min-width: 0; border-top: 1px dashed var(--line); padding-top: 10px; }
  .ver { display: inline-flex; align-items: center; gap: 8px; font-size: 13px; color: var(--muted); }
  select { font: inherit; padding: 4px 8px; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); color: var(--ink); }
  .changes { font-size: 13px; color: var(--muted); margin: 8px 0; }
  .asks { font-size: 13px; margin: 8px 0; }
  .asks ul { list-style: disc; padding-left: 20px; margin: 4px 0 0; color: var(--muted); }
  .asks.warn ul { color: var(--danger); }
  .text { margin: 8px 0; padding: 8px 12px; border: 1px solid var(--line); border-radius: 10px; background: var(--wg-bg, var(--surface)); max-height: 380px; overflow: auto; }
  .text :global(.md) { margin: 0; font-size: 13.5px; }
  .text :global(h2) { font-size: 13.5px; margin: 10px 0 2px; }
  .link { border: 0; background: none; padding: 0; color: var(--accent-text); font: inherit; font-size: 13px; cursor: pointer; }
  .raw { margin: 6px 0; padding: 8px 10px; max-height: 300px; overflow: auto; border-radius: 8px; background: var(--wg-code-bg); border: 1px solid var(--wg-code-line); font: 12px/1.5 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; margin-top: 10px; }
  .hint { margin: 8px 0 0; font-size: 12.5px; color: var(--faint); }
  .ok { flex: 1 1 100%; display: flex; align-items: center; gap: 6px; margin: 6px 0 0; font-size: 13px; color: var(--ok); }
  .err { flex: 1 1 100%; display: flex; align-items: center; gap: 6px; margin: 6px 0 0; font-size: 13px; color: var(--danger); }
  textarea { width: 100%; box-sizing: border-box; padding: 8px 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--wg-bg, var(--surface)); color: var(--ink); font: 12.5px/1.5 var(--mono); resize: vertical; }
  .file { position: relative; overflow: hidden; cursor: pointer; }
  .file input { position: absolute; inset: 0; opacity: 0; cursor: pointer; }
  .review { margin-top: 12px; padding: 12px 14px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); display: flex; flex-direction: column; gap: 3px; }
  .review[data-ok='false'] { border-color: color-mix(in srgb, var(--danger) 45%, transparent); }
  .refused-title { display: flex; align-items: center; gap: 6px; margin: 0; color: var(--danger); font-weight: 600; font-size: 14px; }
  .refused { list-style: disc; padding-left: 20px; margin: 4px 0 0; font-size: 13px; color: var(--danger); }
  .title { font-size: 15px; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 14px; }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } }
</style>
