<script>
  import { onMount } from 'svelte';
  import { api, listOf, idOf, newActionId } from '#lib/api.js';

  let threads = [];
  let error = '';
  let loading = true;
  let raw = null;

  async function load() {
    loading = true;
    error = '';
    try {
      const payload = await api.threads();
      raw = payload;
      threads = listOf(payload, 'threads', 'items', 'data');
    } catch (e) {
      error = `${e.message} — ${JSON.stringify(e.payload ?? null).slice(0, 200)}`;
    } finally {
      loading = false;
    }
  }

  async function create() {
    error = '';
    try {
      const payload = await api.newThread(newActionId());
      const id = idOf(payload, 'thread_id', 'id');
      if (!id) throw new Error(`pas d'id de thread dans ${JSON.stringify(payload)}`);
      location.href = `/t/${id}`;
    } catch (e) {
      error = `${e.message} — ${JSON.stringify(e.payload ?? null).slice(0, 200)}`;
    }
  }

  onMount(load);
</script>

<div class="bar">
  <h1>Conversations</h1>
  <div>
    <button class="ghost" onclick={load} disabled={loading}>Rafraîchir</button>
    <button onclick={create}>Nouvelle conversation</button>
  </div>
</div>

{#if error}<p class="err">{error}</p>{/if}

{#if loading}
  <p class="muted">Chargement…</p>
{:else if threads.length === 0}
  <p class="muted">Aucune conversation. « Nouvelle conversation » en crée une.</p>
{:else}
  <ul class="list">
    {#each threads as t}
      <li>
        <a href={`/t/${idOf(t, 'thread_id', 'id')}`}>
          <strong>{t.title ?? '(sans titre)'}</strong>
          <span class="muted">{t.updated_at ?? t.created_at ?? ''}</span>
        </a>
      </li>
    {/each}
  </ul>
{/if}

<details class="raw">
  <summary>Réponse brute de <code>GET /threads</code></summary>
  <pre>{JSON.stringify(raw, null, 2)}</pre>
</details>
