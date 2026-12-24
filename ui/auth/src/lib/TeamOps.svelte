<script>
  // A team's « Opérations », for the superadmins (wgd-cp, cp/src/serve_ops.rs):
  // its state (containers, agent, last deploy, images), its AI key (read
  // only, as `wgd llm <id>`), and what `wgd` runs for it, each a task the
  // page follows: deploy, resync the members, MCP access, persona, sites,
  // workspace from GitHub.
  import { get } from './api.js'
  import { usd, when } from './fmt.js'

  let { team, cp, act, busy = false } = $props()

  const OPS = [
    ['deploy', 'Redéployer', "La stack de l'équipe avec les images qu'elle a (quelques minutes ; le chat redémarre).", true],
    ['sync-users', 'Resynchroniser les membres', 'Connexions (wgd-auth) et membres connus de l\'assistant, depuis customer.toml.'],
    ['connect-mcp', 'Régénérer les accès MCP', "L'accès de chaque membre aux outils de l'assistant."],
    ['persona', 'Régénérer la persona', "La consigne de base de l'assistant (équipe, modules) ; appliquée dès la réponse suivante."],
    ['sites', 'Reconstruire les sites', 'Les sites en ligne, depuis la branche principale de l\'espace.'],
    ['pull', "Mettre à jour l'espace", "La copie de l'espace sur le serveur, depuis GitHub."],
  ]
  const running = $derived(cp.task?.state === 'running')
  const off = $derived(busy || running)

  let st = $state(null), failed = $state('')
  async function load() {
    try {
      st = await get(`/api/ops/${encodeURIComponent(team.id)}/state`)
      failed = ''
    } catch (e) {
      failed = e.code
    }
  }
  // Again when the team changes or one of its tasks ends.
  const key = $derived(`${team.id}:${cp.task?.id ?? ''}:${cp.task?.state ?? ''}`)
  $effect(() => {
    if (key.endsWith(':running')) return
    load()
  })

  function run(op) {
    if (op[3] && !confirm(`${op[1]} ${team.name} ? ${op[2]}`)) return
    act(`ops/run/${op[0]}`, {})
  }
  const up = $derived((st?.containers ?? []).filter((c) => c.state === 'running').length)
  const ai = $derived(st?.ai ?? null)
</script>

<section class="panel full" id="operations">
  <h2>Opérations
    {#if st}<span class="n">{st.deployed ? `déployée${st.deployed_at ? ' le ' + when(st.deployed_at) : ''}` : 'pas déployée'}</span>{/if}
  </h2>
  {#if failed}
    <p class="hint warn">État indisponible (wgd-cp ne répond pas).</p>
  {:else if !st}
    <p class="empty">Lecture de l'état…</p>
  {:else}
    <div class="kv">
      <div><span>Conteneurs</span><b>{up} / {st.containers.length}</b></div>
      <div><span>Assistant</span><b class:ok={st.health === 'ready'} class:bad={st.health !== 'ready'}>{st.health === 'ready' ? 'répond' : 'ne répond pas'}</b></div>
      <div><span>Clé IA</span>
        {#if !ai}<b>—</b>
        {:else if ai.kind === 'byok'}<b>celle de l'équipe</b>{#if ai.key}<small>{usd(ai.key.used_month)} ce mois</small>{/if}
        {:else if ai.kind === 'endpoint'}<b>{ai.host}</b><small>{ai.model}</small>
        {:else if ai.kind === 'shared'}<b>partagée</b>
        {:else if ai.error}<b>?</b><small>OpenRouter injoignable</small>
        {:else if !ai.key}<b>pas encore créée</b>
        {:else}<b class:bad={ai.key.disabled}>{ai.key.disabled ? 'désactivée' : `${usd(ai.key.remaining)} restants`}</b><small>limite {usd(ai.key.limit)} · {usd(ai.key.used_month)} ce mois · {usd(ai.key.used_total)} au total</small>{/if}
      </div>
    </div>
    {#if st.containers.length}
      <details class="ctr">
        <summary>Conteneurs et images</summary>
        <div class="tbl"><table>
          <thead><tr><th>Service</th><th>État</th><th class="hide-sm">Image</th></tr></thead>
          <tbody>
            {#each st.containers as c (c.service)}
              <tr><td><code>{c.service}</code></td><td>{#if c.state === 'running'}<span class="pill pos">{c.status || 'en marche'}</span>{:else}<span class="pill grey">{c.status || c.state}</span>{/if}</td><td class="hide-sm"><code class="img">{c.image}</code></td></tr>
            {/each}
          </tbody>
        </table></div>
      </details>
    {/if}
  {/if}
  <div class="ops">
    {#each OPS as op (op[0])}
      <button class="btn sm" type="button" disabled={off} title={op[2]} onclick={() => run(op)}>{op[1]}</button>
    {/each}
  </div>
  <p class="hint">Chaque bouton lance sur le serveur ce que <code>wgd</code> fait pour l'équipe ; une opération à la fois, suivie ci-dessus. Les changements de réglages redéploient déjà d'eux-mêmes.</p>
</section>

<style>
  .kv small { display: block; color: var(--faint); font-size: 12px; overflow-wrap: anywhere; }
  .kv b.ok { color: var(--positive-text); }
  .kv b.bad { color: var(--danger-text); }
  .ops { display: flex; flex-wrap: wrap; gap: 8px; margin: 4px 0 12px; }
  .ctr { margin: 0 0 12px; }
  .ctr summary { cursor: pointer; color: var(--muted); font-size: 13px; font-weight: 600; margin-bottom: 6px; }
  code.img { font-size: 12px; overflow-wrap: anywhere; }
</style>
