<script>
  // What asks for confirmation in the chat (the gate, agent/src/tools.rs):
  // every member sees the rules, admins change them. The team's rules live
  // in its workspace (assistant/permissions.toml), written by the agent for
  // the admin; the fixed ones (`always`) cannot be removed.
  import { onMount } from 'svelte'
  import { api } from '#lib/api.js'
  import { base } from '#lib/base.js'
  import { app } from '#lib/state.svelte.js'
  import Icon from '#lib/Icon.svelte'
  import { ruleText, ruleNames, toolLabel } from '#lib/tools.js'

  let data = $state(null)
  let rules = $state([])
  let error = $state('')
  let busy = $state(false)
  let pick = $state('')
  let cond = $state('')

  const FROM = { team: 'Règles de l\'équipe', operator: 'Règles par défaut (wagudesk)', default: 'Règles par défaut (wagudesk)' }

  function take(d) {
    data = d
    rules = [...d.rules]
  }

  onMount(async () => {
    try { take(await api.permissions()) } catch (e) { error = e.message }
  })

  const dirty = $derived(data && JSON.stringify(rules) !== JSON.stringify(data.rules))
  const available = (rule) => !data?.tools?.length || data.tools.some((t) => ruleNames(rule, t.name))
  // Tools without an unconditional rule yet (to add one).
  const choices = $derived((data?.tools ?? []).filter((t) => !rules.concat(data?.always ?? []).some((r) => !r.includes('+') && ruleNames(r, t.name))))

  function add() {
    if (!pick) return
    const tool = pick.split('__').at(-1)
    const c = cond.trim().replace(/\s+/g, '')
    const rule = c ? `${tool}+${c}` : tool
    if (!rules.includes(rule)) rules = [...rules, rule]
    pick = ''
    cond = ''
  }

  async function save(ask) {
    busy = true
    error = ''
    try { take(await api.setPermissions(ask)) } catch (e) { error = e.message } finally { busy = false }
  }
</script>


<div class="page">
  <div class="col">
    <h1><Icon name="shield" size={22} /> Confirmations</h1>
    <p class="lead">Ces actions de l'assistant attendent votre accord dans la conversation (boutons « Autoriser » et « Refuser ») avant d'être faites.</p>
    <p class="lead journal-link">Ce qui a été demandé, approuvé ou refusé, et ce qui s'est passé : <a href="{base}/activite?vue=journal">le journal des actions sensibles</a>.</p>
    {#if error}<div class="fail"><Icon name="alert" size={15} /> {error}</div>{/if}
    {#if !data && !error}
      <p class="muted">Chargement…</p>
    {:else if data}
      <section>
        <h2>Toujours demandées</h2>
        <p class="muted">Fixées par wagudesk : la mémoire de l'équipe (que tout le monde lit), les requêtes web qui ne sont pas une simple lecture et l'ouverture d'une pull request sur GitHub.</p>
        <ul>
          {#each data.always as r}
            {@const t = ruleText(r)}
            <li class="locked"><span class="lbl">{t.label}</span>{#if t.server}<span class="srv">{t.server}</span>{/if}<span class="when">{t.when}</span><code>{r}</code></li>
          {/each}
        </ul>
      </section>

      <section>
        <h2>{FROM[data.from] ?? 'Règles'}</h2>
        {#if !data.editable}
          <p class="muted">{app.me?.role === 'admin' || app.me?.role === 'owner' ? 'La mémoire de l\'équipe est injoignable : rien ne peut changer pour l\'instant.' : 'Seuls les admins de l\'équipe peuvent les changer.'}</p>
        {/if}
        <ul>
          {#each rules as r (r)}
            {@const t = ruleText(r)}
            <li class:off={!available(r)}>
              <span class="lbl">{t.label}</span>{#if t.server}<span class="srv">{t.server}</span>{/if}<span class="when">{t.when}</span><code>{r}</code>
              {#if !available(r)}<span class="na">outil absent</span>{/if}
              {#if data.editable}
                <button class="icon del" title="Ne plus demander" aria-label="Ne plus demander" onclick={() => (rules = rules.filter((x) => x !== r))}><Icon name="x" size={15} /></button>
              {/if}
            </li>
          {:else}
            <li class="none">Rien d'autre ne demande de confirmation.</li>
          {/each}
        </ul>

        {#if data.editable}
          <div class="add">
            <select bind:value={pick} aria-label="Outil">
              <option value="">Demander aussi pour…</option>
              {#each choices as t}
                {@const l = toolLabel(t.name)}
                <option value={t.name} title={t.description}>{l.label}{l.server ? ` (${l.server})` : ''}</option>
              {/each}
            </select>
            <input bind:value={cond} placeholder="condition (facultatif), ex. code ou confirmed=true" aria-label="Condition" />
            <button class="btn ghost" disabled={!pick} onclick={add}><Icon name="plus" size={15} /> Ajouter</button>
          </div>
          <div class="save">
            <button class="btn" disabled={!dirty || busy} onclick={() => save(rules)}>Enregistrer</button>
            {#if dirty}<button class="btn ghost" disabled={busy} onclick={() => (rules = [...data.rules])}>Annuler</button>{/if}
            {#if data.from === 'team'}<button class="btn ghost" disabled={busy} onclick={() => save(null)}>Revenir aux règles par défaut</button>{/if}
          </div>
          <p class="muted small">Enregistré dans le dépôt de l'équipe (assistant/permissions.toml), à votre nom ; en vigueur dès le prochain appel. L'assistant ne peut pas les changer lui-même.</p>
        {/if}
      </section>
    {/if}
  </div>
</div>

<style>
  .page { flex: 1; overflow-y: auto; }
  .col { max-width: 780px; margin: 0 auto; padding: 28px 20px 40px; }
  h1 { display: flex; align-items: center; gap: 10px; font: 600 24px var(--title); margin: 0 0 6px; }
  h2 { font: 600 16px var(--title); margin: 0 0 4px; }
  .lead { color: var(--muted); margin: 0 0 22px; }
  .lead:has(+ .journal-link) { margin-bottom: 6px; }
  .journal-link { font-size: 14px; }
  section { margin-bottom: 26px; }
  .muted { color: var(--faint); font-size: 13.5px; margin: 0 0 10px; }
  .small { font-size: 12.5px; margin-top: 10px; }
  ul { list-style: none; padding: 0; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; padding: 9px 12px; border-top: 1px solid var(--line); font-size: 14px; }
  li:first-child { border-top: 0; }
  li.off { opacity: .6; }
  li.none { color: var(--faint); }
  .lbl { font-weight: 550; }
  .srv, .na { font-size: 12px; color: var(--faint); background: var(--sand); border-radius: 6px; padding: 1px 6px; }
  .when { color: var(--muted); font-size: 13px; }
  code { margin-left: auto; font: 12px var(--mono); color: var(--faint); overflow-wrap: anywhere; }
  .del { width: 28px; height: 28px; }
  .add { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
  .add select, .add input { height: 36px; border: 1px solid var(--line); border-radius: 9px; background: var(--surface); color: var(--ink); padding: 0 10px; font: inherit; font-size: 14px; min-width: 0; }
  .add select { flex: 1 1 220px; }
  .add input { flex: 1 1 220px; }
  .save { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
  .fail { display: flex; align-items: center; gap: 8px; padding: 9px 12px; border-radius: 10px; background: var(--danger-soft); color: var(--danger); font-size: 14px; margin-bottom: 14px; }
  @media (max-width: 640px) { .col { padding: 18px 12px 32px; } code { margin-left: 0; flex-basis: 100%; } }
</style>
