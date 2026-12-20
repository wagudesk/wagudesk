<script>
  // The interactive browser (agent/src/browser.rs, docs/BACKLOG.md 12): my
  // session in this conversation, under its last browser call. The card
  // says who has the control and opens the browser: the page as the
  // assistant reads it (text, links), its forms. The person takes the
  // control to sign in: the assistant stops, she follows links and sends
  // a form after a « Vérifier avant d'envoyer » step; what she types goes
  // to the site only (cleared here once sent). Then she gives it back.
  import Icon from './Icon.svelte'
  import { api } from './api.js'

  let { thread, result = null, live = false } = $props()

  let v = $state(null)
  let error = $state('')
  let busy = $state(false)
  let open = $state(false)
  let address = $state('')
  // The fields as she fills them, per form: {name: value}; a radio group:
  // the value chosen; a group of check boxes: the values checked.
  let values = $state({})
  // The form waiting for her yes: {form, button}.
  let pending = $state(null)
  let given = $state('')

  const s = $derived(v?.session ?? null)
  const page = $derived(s?.page ?? null)
  const mine = $derived(s?.control === 'person')

  async function run(f) {
    busy = true
    error = ''
    try { v = await f() } catch (e) { error = e.message } finally { busy = false }
  }
  const load = () => run(() => api.browser(thread))
  $effect(() => { thread; result; load() })

  const take = () => run(() => api.browserControl(thread, true)).then(() => { open = true; given = '' })
  async function giveBack() {
    values = {}
    pending = null
    await run(() => api.browserControl(thread, false))
    if (error) return
    // The assistant is told, in the conversation, that it may go on.
    try { await api.send(thread, { id: crypto.randomUUID(), text: 'J\'ai rendu la main sur le navigateur : tu peux continuer.' }); given = 'L\'assistant est prévenu : il reprend où vous vous êtes arrêtée.' } catch (e) { error = e.message }
  }
  async function closeSession() {
    values = {}
    pending = null
    await run(() => api.browserClose(thread))
    open = false
  }
  const follow = (n) => mine && !busy && run(() => api.browserOpen(thread, { link: n }))
  function go(e) {
    e.preventDefault()
    if (address.trim()) run(() => api.browserOpen(thread, { url: address.trim() }))
  }
  function check(e, fi, bi) {
    e.preventDefault()
    pending = { form: fi, button: bi }
  }
  async function send() {
    const { form, button } = pending
    const vals = { ...(values[form] ?? {}) }
    // The boxes and radios as shown (the page's own state if untouched).
    for (const x of page.forms[form].fields) {
      if (x.kind === 'checkbox') vals[x.name] = boxes(form, x.name)
      else if (x.kind === 'radio') vals[x.name] = radio(form, x.name)
    }
    pending = null
    await run(() => api.browserSubmit(thread, form, vals, button))
    // Never kept here once sent.
    values = {}
  }
  const val = (fi, name) => values[fi]?.[name] ?? ''
  const setVal = (fi, name, x) => { values = { ...values, [fi]: { ...(values[fi] ?? {}), [name]: x } } }
  const own = (x) => x.value || 'on'
  // A group of check boxes (one name): the values checked.
  const boxes = (fi, name) => values[fi]?.[name] ?? page.forms[fi].fields.filter((x) => x.kind === 'checkbox' && x.name === name && x.checked).map(own)
  const toggle = (fi, x, on) => setVal(fi, x.name, [...boxes(fi, x.name).filter((v) => v !== own(x)), ...(on ? [own(x)] : [])])
  // A radio group: the one value chosen ('' none).
  const radio = (fi, name) => { const v = values[fi]?.[name]; if (v !== undefined) return v; const c = page.forms[fi].fields.find((x) => x.kind === 'radio' && x.name === name && x.checked); return c ? own(c) : '' }
  const on = (fi, x) => x.kind === 'radio' ? radio(fi, x.name) === own(x) : boxes(fi, x.name).includes(own(x))
  // « Customer name: » shown with its own colon once.
  const bare = (l) => (l ?? '').replace(/\s*:\s*$/, '')

  // The text with its links: "[#n]" becomes a button.
  const pieces = $derived.by(() => {
    if (!page?.text) return []
    const out = []
    const re = /\[#(\d+)\]/g
    let last = 0, m
    while ((m = re.exec(page.text))) {
      out.push({ text: page.text.slice(last, m.index) })
      const n = Number(m[1])
      out.push({ link: n, url: page.links[n - 1]?.url ?? '' })
      last = m.index + m[0].length
    }
    out.push({ text: page.text.slice(last) })
    return out
  })
  const time = (t) => t ? new Date(t).toLocaleTimeString('fr-CH', { hour: '2-digit', minute: '2-digit' }) : ''
  const shown = (f, x) => x.kind === 'password' ? (val(f, x.name) ? '••••••••' : '(vide)') : (x.kind === 'radio' ? 'choisi' : x.kind === 'checkbox' ? 'coché' : (val(f, x.name) || x.value || '(vide)'))
  // What leaves, as the confirmation lists it: a box or a radio only when on.
  const sent = (fi) => page.forms[fi].fields.filter((x) => (x.kind !== 'checkbox' && x.kind !== 'radio') || on(fi, x))
  const INPUT = new Set(['text', 'email', 'password', 'number', 'tel', 'url', 'search', 'date', 'time', 'datetime-local', 'month', 'week'])
</script>

{#if v && v.session !== undefined}
  <div class="bc" data-testid="browser-card" data-control={s?.control ?? 'none'}>
    <div class="head">
      <Icon name="globe" size={16} /> <span>Navigateur</span>
      {#if s}<span class="badge" class:mine>{mine ? 'vous avez la main' : 'l\'assistant navigue'}</span>{/if}
    </div>
    {#if s}
      <div class="where">{page?.title || page?.host || 'Pas encore de page'}{#if page?.host}<span class="host"> · {page.host}</span>{/if}</div>
      {#if s.reason}<p class="reason"><Icon name="info" size={14} /> {s.reason}</p>{/if}
      <div class="actions">
        <button class="btn small" disabled={busy} onclick={() => (open = true)}><Icon name="external" size={14} /> Ouvrir le navigateur</button>
        {#if !mine}<button class="btn ghost small" disabled={busy} onclick={take}>Prendre la main</button>{/if}
      </div>
      <p class="hint">Se ferme vers {time(s.expires_at)} sans action ; ses cookies et pages sont alors effacés.</p>
    {:else}
      <p class="hint">Session fermée ou expirée : ses cookies et pages sont effacés.</p>
    {/if}
    {#if error && !open}<p class="err">{error}</p>{/if}
  </div>
{/if}

{#if open && v}
  <div class="veil" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) open = false }}>
    <div class="win" role="dialog" aria-label="Navigateur" data-testid="browser-window">
      <header>
        <Icon name="globe" size={17} />
        <strong>Navigateur</strong>
        <span class="badge" class:mine>{!s ? 'fermé' : mine ? 'vous avez la main' : 'l\'assistant a la main'}</span>
        <button class="x" aria-label="Fermer la fenêtre" onclick={() => (open = false)}><Icon name="close" size={18} /></button>
      </header>
      <div class="bar">
        {#if s && mine}
          <span>L'assistant est arrêté pendant que vous avez la main. Ce que vous tapez part au site, n'est pas enregistré et ne lui est pas montré.</span>
          <button class="btn small" disabled={busy} onclick={giveBack}>Rendre la main à l'assistant</button>
        {:else if s}
          <span>Vous voyez ce que l'assistant lit. Prenez la main pour vous connecter ou agir vous-même.</span>
          <button class="btn small" disabled={busy} onclick={take}>Prendre la main</button>
        {:else}
          <span>Pas de session ouverte.</span>
          <button class="btn small" disabled={busy} onclick={take}>Ouvrir et prendre la main</button>
        {/if}
      </div>
      {#if s?.reason && mine}<p class="reason"><Icon name="info" size={14} /> {s.reason}</p>{/if}
      {#if given}<p class="ok">{given}</p>{/if}
      {#if error}<p class="err">{error}</p>{/if}
      {#if mine}
        <form class="addr" onsubmit={go}>
          <input bind:value={address} placeholder={`Adresse sur ${v.sites.join(', ')}`} aria-label="Adresse" />
          <button class="btn ghost small" disabled={busy}>Ouvrir</button>
        </form>
      {/if}
      {#if page}
        <div class="url"><code>{page.url}</code> <span>HTTP {page.status}</span></div>
        <article class="page" data-testid="browser-page">
          {#if page.title}<h3>{page.title}</h3>{/if}
          {#if page.note}<p class="hint">{page.note}</p>{/if}
          <div class="text">{#each pieces as p}{#if p.link}<button class="lnk" title={p.url} disabled={!mine || busy} onclick={() => follow(p.link)}>↗</button>{:else}{p.text}{/if}{/each}</div>
        </article>
        {#each page.forms as f, fi}
          <section class="form" data-testid="browser-form">
            <div class="fhead">Formulaire {fi + 1}{f.login ? ' · connexion' : ''} <span class="host">→ {f.method} {f.host}</span></div>
            {#if f.payment}
              <p class="warn">Formulaire de paiement : il ne s'envoie pas d'ici. Faites-le sur le site, dans votre propre navigateur.</p>
            {:else if f.files}
              <p class="warn">Ce formulaire envoie un fichier : pas depuis ce navigateur.</p>
            {:else if !mine}
              <p class="hint">Prenez la main pour le remplir ; l'assistant n'envoie jamais de formulaire.</p>
            {:else}
              <form onsubmit={(e) => check(e, fi, f.buttons.length ? 0 : null)}>
                {#each f.fields as x}
                  {#if x.kind === 'checkbox' || x.kind === 'radio'}
                  <label class="fld chk">
                    {#if x.kind === 'radio'}
                      <input type="radio" name={`f${fi}-${x.name}`} value={own(x)} checked={on(fi, x)} onchange={() => setVal(fi, x.name, own(x))} />
                    {:else}
                      <input type="checkbox" name={`f${fi}-${x.name}`} value={own(x)} checked={on(fi, x)} onchange={(e) => toggle(fi, x, e.currentTarget.checked)} />
                    {/if}
                    <span>{bare(x.label)}{x.required ? ' *' : ''}</span>
                  </label>
                  {:else}
                  <label class="fld">
                    <span>{bare(x.label)}{x.required ? ' *' : ''}</span>
                    {#if x.kind === 'select'}
                      <select value={val(fi, x.name) || (x.options.find((o) => o.selected) ?? x.options[0])?.value} onchange={(e) => setVal(fi, x.name, e.currentTarget.value)}>
                        {#each x.options as o}<option value={o.value}>{o.label}</option>{/each}
                      </select>
                    {:else if x.kind === 'textarea'}
                      <textarea name={x.name} value={val(fi, x.name) || x.value || ''} oninput={(e) => setVal(fi, x.name, e.currentTarget.value)}></textarea>
                    {:else}
                      <input type={INPUT.has(x.kind) ? x.kind : 'text'} name={x.name} value={val(fi, x.name) || (x.kind === 'password' ? '' : x.value || '')} oninput={(e) => setVal(fi, x.name, e.currentTarget.value)} autocomplete={x.kind === 'password' ? 'current-password' : 'off'} />
                    {/if}
                  </label>
                  {/if}
                {/each}
                <div class="actions">
                  {#if f.buttons.length}
                    {#each f.buttons as b, bi}<button class="btn small" type="button" disabled={busy} onclick={(e) => check(e, fi, bi)}>{b.label}</button>{/each}
                  {:else}
                    <button class="btn small" disabled={busy}>Envoyer</button>
                  {/if}
                </div>
              </form>
              {#if pending?.form === fi}
                <div class="confirm" role="alertdialog" aria-label="Avant d'envoyer" data-testid="browser-confirm">
                  <strong>Envoyer ce formulaire à {f.host} ?</strong>
                  <ul>{#each sent(fi) as x}<li><span>{bare(x.label)}</span> {shown(fi, x)}</li>{:else}<li>Aucun champ rempli.</li>{/each}</ul>
                  {#if f.plain && f.login}
                    <p class="warn" data-testid="browser-plain">Ce formulaire partirait sans chiffrement (http) : un mot de passe ne s'envoie pas ainsi. Ouvrez l'adresse https du site.</p>
                  {:else if f.plain}
                    <p class="warn" data-testid="browser-plain">Attention : ce formulaire part sans chiffrement (http) ; ce que vous avez tapé peut être lu en route.</p>
                  {/if}
                  <p class="hint">L'envoi est noté au journal (le site, le résultat ; jamais ce que vous avez tapé).</p>
                  <div class="actions">
                    <button class="btn small" disabled={busy || (f.plain && f.login)} onclick={send}>Envoyer</button>
                    <button class="btn ghost small" onclick={() => (pending = null)}>Annuler</button>
                  </div>
                </div>
              {/if}
            {/if}
          </section>
        {/each}
      {:else if s}
        <p class="hint">Pas encore de page{mine ? ' : ouvrez une adresse ci-dessus.' : '.'}</p>
      {/if}
      <footer>
        <p class="rule" data-testid="browser-rule">{v.rule}</p>
        <p class="hint">Sites autorisés : {v.sites.join(', ')}. Pas de JavaScript : une page qui en a besoin peut sembler vide.</p>
        {#if s}<button class="btn danger small" disabled={busy} onclick={closeSession}><Icon name="trash" size={14} /> Fermer la session et l'effacer</button>{/if}
      </footer>
    </div>
  </div>
{/if}

<style>
  .bc { margin: 8px 0; padding: 12px 14px; border-radius: 12px; border: 1px solid var(--line); background: var(--surface); font-size: 14px; }
  .head { display: flex; align-items: center; gap: 7px; color: var(--accent-text); font-size: 12.5px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
  .badge { margin-left: auto; text-transform: none; letter-spacing: 0; font-weight: 550; font-size: 12px; color: var(--muted); background: var(--sand); border-radius: 6px; padding: 1px 8px; }
  .badge.mine { color: var(--accent-text); background: var(--accent-soft); }
  .where { margin: 6px 0 2px; font-weight: 600; color: var(--ink); overflow-wrap: anywhere; }
  .host { color: var(--faint); font-weight: 400; font-size: 12.5px; }
  .reason { display: flex; gap: 6px; align-items: flex-start; margin: 6px 0 0; padding: 8px 10px; border-radius: 8px; background: var(--accent-soft); color: var(--ink); font-size: 13.5px; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
  .hint { margin: 6px 0 0; font-size: 12.5px; color: var(--faint); }
  .err { margin: 8px 0 0; color: var(--danger); font-size: 13px; }
  .ok { margin: 8px 0 0; color: var(--wg-ok); font-size: 13px; }
  .warn { margin: 6px 0 0; color: var(--danger); font-size: 13px; }
  .veil { position: fixed; inset: 0; z-index: 60; background: rgb(0 0 0 / .45); display: flex; align-items: center; justify-content: center; padding: 16px; }
  .win { width: min(880px, 100%); max-height: 100%; overflow: auto; background: var(--surface); border: 1px solid var(--line); border-radius: 14px; padding: 14px 16px; display: flex; flex-direction: column; gap: 8px; color: var(--ink); }
  header { display: flex; align-items: center; gap: 8px; }
  header .badge { margin-left: 8px; }
  .x { margin-left: auto; background: none; border: 0; color: var(--muted); cursor: pointer; padding: 4px; }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 10px 12px; border-radius: 10px; background: var(--sand); font-size: 13.5px; }
  .bar span { flex: 1 1 260px; }
  .addr { display: flex; gap: 8px; }
  .addr input { flex: 1; min-width: 0; }
  input, select, textarea { font: inherit; padding: 6px 9px; border-radius: 8px; border: 1px solid var(--wg-line-2, var(--line)); background: var(--paper); color: var(--ink); }
  .url { display: flex; gap: 10px; align-items: baseline; color: var(--muted); font-size: 12.5px; overflow-wrap: anywhere; }
  code { font: 12px var(--mono); }
  .page { border: 1px solid var(--line); border-radius: 10px; padding: 10px 12px; max-height: 45vh; overflow: auto; }
  .page h3 { margin: 0 0 6px; font-size: 15px; }
  .text { white-space: pre-wrap; font-size: 13.5px; line-height: 1.5; overflow-wrap: anywhere; }
  .lnk { border: 1px solid var(--line); background: var(--accent-soft); color: var(--accent-text); border-radius: 5px; font-size: 11px; padding: 0 4px; margin: 0 2px; cursor: pointer; }
  .lnk:disabled { cursor: default; opacity: .7; }
  .form { border: 1px solid var(--line); border-radius: 10px; padding: 10px 12px; }
  .fhead { font-weight: 600; font-size: 13.5px; }
  .fld { display: grid; gap: 3px; margin-top: 8px; font-size: 13px; }
  .fld span { color: var(--muted); }
  .fld.chk { display: flex; align-items: center; gap: 8px; width: fit-content; cursor: pointer; }
  .fld.chk span { color: var(--ink); }
  .fld.chk input { margin: 0; padding: 0; width: 16px; height: 16px; flex: none; accent-color: var(--accent); }
  .confirm { margin-top: 10px; padding: 10px 12px; border-radius: 10px; border: 1px solid var(--accent); background: var(--accent-soft); font-size: 13.5px; }
  .confirm ul { margin: 6px 0 0; padding-left: 18px; }
  .confirm li span { color: var(--muted); }
  .confirm li span::after { content: ' :'; }
  footer { border-top: 1px solid var(--line); padding-top: 8px; display: grid; gap: 6px; justify-items: start; }
  .rule { margin: 0; font-size: 12.5px; color: var(--muted); }
  @media (max-width: 600px) { .veil { padding: 0; } .win { border-radius: 0; height: 100%; } }
</style>
