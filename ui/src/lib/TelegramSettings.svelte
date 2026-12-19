<script>
  // « Telegram » (docs/BACKLOG.md 07, agent/src/telegram.rs): the team's
  // bot, when the team has it. Link my account with a one-time code (never
  // by the Telegram identity alone), choose what it gets, unlink.
  import { onMount, onDestroy } from 'svelte'
  import { api } from './api.js'
  import Icon from './Icon.svelte'

  let tg = $state(null) // GET /telegram
  let code = $state(null) // {code, url, bot, expires_at, minutes}
  let busy = $state(false)
  let error = $state('')
  let note = $state('')
  let timer = null

  async function load() {
    try {
      tg = await api.telegram()
      // Linked meanwhile from Telegram: the code is spent.
      if (tg.linked && code) { code = null; note = 'Compte lié.' }
    } catch (e) { error = e.message }
  }

  onMount(load)
  onDestroy(() => clearInterval(timer))

  async function newCode() {
    busy = true; error = ''; note = ''
    try {
      code = await api.telegramCode()
      clearInterval(timer)
      // Until it is used or expires: the page sees the link made.
      timer = setInterval(() => {
        if (!code || new Date(code.expires_at) < new Date()) { clearInterval(timer); code = null; return }
        load()
      }, 3000)
    } catch (e) { error = e.message }
    busy = false
  }

  async function set(k, v) {
    error = ''; note = ''
    try { tg = await api.telegramSet({ [k]: v }) } catch (e) { error = e.message }
  }

  async function unlink() {
    if (!confirm('Délier ce compte Telegram ? Il ne pourra plus rien demander ni recevoir.')) return
    busy = true; error = ''; note = ''
    try { await api.telegramUnlink(); await load(); note = 'Compte délié.' } catch (e) { error = e.message }
    busy = false
  }

  const since = (d) => new Date(d).toLocaleDateString('fr-CH', { day: 'numeric', month: 'long', year: 'numeric' })
</script>

{#if tg?.on}
  <div class="device" data-testid="telegram">
    <div class="head"><Icon name="send" size={15} /> <strong>Telegram</strong>
      {#if tg.linked}<span class="chip on">lié</span>{:else}<span class="chip">pas lié</span>{/if}
    </div>
    {#if tg.linked}
      <p class="hint">Lié à {tg.linked.name || 'un compte Telegram'} depuis le {since(tg.linked.since)}. Écrivez au bot{tg.bot ? ` @${tg.bot}` : ''} : il répond avec vos accès, dans votre conversation « Telegram ». Une action à confirmer se confirme toujours ici.</p>
      <div class="sts" role="group" aria-label="Ce que Telegram reçoit">
        <label><input type="checkbox" id="tg-notify" checked={tg.linked.notify} onchange={(e) => set('notify', e.currentTarget.checked)} /> Mes notifications (titre et état)</label>
        <label><input type="checkbox" id="tg-text" checked={tg.linked.text} onchange={(e) => set('text', e.currentTarget.checked)} /> Le texte des réponses (sinon un lien)</label>
      </div>
      <div class="actions"><button class="btn ghost small" disabled={busy} onclick={unlink}>Délier</button></div>
    {:else if code}
      <p class="hint">Envoyez ce code au bot{code.bot ? ` @${code.bot}` : ''} dans les {code.minutes} minutes : <code class="code" data-testid="telegram-code">/start {code.code}</code></p>
      <div class="actions">
        {#if code.url}<a class="btn small" href={code.url} target="_blank" rel="noopener noreferrer">Ouvrir Telegram</a>{/if}
        <button class="btn ghost small" disabled={busy} onclick={newCode}>Nouveau code</button>
      </div>
    {:else}
      <p class="hint">Parlez à l'assistant et recevez vos notifications dans Telegram. Le compte se lie avec un code à usage unique créé ici.</p>
      <div class="actions"><button class="btn small" disabled={busy} onclick={newCode}>Lier un compte</button></div>
    {/if}
    {#if error}<p class="err">{error}</p>{/if}
    {#if note}<p class="ok">{note}</p>{/if}
  </div>
{/if}

<style>
  .device { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); padding: 10px 12px; display: grid; gap: 8px; margin-bottom: 12px; }
  .head { display: flex; align-items: center; gap: 8px; color: var(--muted); }
  .head strong { color: var(--ink); }
  .chip { font-size: 12px; font-weight: 600; padding: 2px 8px; border-radius: 999px; background: var(--sand); color: var(--muted); }
  .chip.on { background: var(--ok-soft); color: var(--ok); }
  .hint { margin: 0; font-size: 13px; color: var(--faint); overflow-wrap: anywhere; }
  .code { font-size: 14px; color: var(--ink); user-select: all; white-space: nowrap; }
  .sts { display: flex; flex-wrap: wrap; gap: 6px 14px; font-size: 14px; }
  .sts label { display: inline-flex; align-items: center; gap: 6px; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .small { height: 28px; padding: 0 10px; font-size: 13px; display: inline-flex; align-items: center; text-decoration: none; }
  .err { margin: 0; font-size: 13px; color: var(--danger); }
  .ok { margin: 0; font-size: 13px; color: var(--ok); }
</style>
