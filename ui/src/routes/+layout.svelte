<script>
  import { onMount } from 'svelte';
  import { page } from '$app/stores';
  import { conn, loadConn, saveConn, forgetConn, api } from '#lib/api.js';
  import '../app.css';

  let base = '';
  let token = '';
  let probing = false;
  let probeMsg = '';
  let session = null;

  onMount(() => {
    loadConn();
    base = $conn.base;
    token = $conn.token;
  });

  async function connect() {
    probing = true;
    probeMsg = '';
    saveConn(base, token);
    try {
      const ok = await api.health();
      session = await api.session();
      probeMsg = ok ? 'health OK' : 'health KO (on continue quand même)';
    } catch (e) {
      probeMsg = `Échec : ${e.message} — ${JSON.stringify(e.payload ?? null).slice(0, 200)}`;
    } finally {
      probing = false;
    }
  }

  function disconnect() {
    forgetConn();
    session = null;
    probeMsg = '';
  }
</script>

<header class="top">
  <a href="/">wagu<span> · POC UI</span></a>
  {#if $conn.token}
    <nav>
      <a class:on={$page.url.pathname === '/'} href="/">Conversations</a>
      <button class="ghost" onclick={disconnect}>Déconnexion</button>
    </nav>
  {/if}
</header>

{#if !$conn.token}
  <main class="gate">
    <h1>Brancher l'UI sur un stack</h1>
    <p class="muted">
      Base : l'origine du stack (la gateway), par exemple <code>http://127.0.0.1:3101</code>.
      Token : le <code>wgk_…</code> de la gateway, ou directement un token IronClaw.
    </p>
    <label>Base URL <input bind:value={base} placeholder="http://127.0.0.1:3101" /></label>
    <label>Token <input bind:value={token} type="password" placeholder="wgk_…" /></label>
    <button onclick={connect} disabled={probing || !base || !token}>
      {probing ? 'Connexion…' : 'Se connecter'}
    </button>
    {#if probeMsg}<p class="err">{probeMsg}</p>{/if}
  </main>
{:else}
  <main><slot /></main>
  {#if session}
    <details class="raw"><summary>session</summary><pre>{JSON.stringify(session, null, 2)}</pre></details>
  {/if}
{/if}
