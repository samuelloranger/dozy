<script>
  import { onMount } from 'svelte';
  import { apiGet, app, replaceQuery, setTitle } from '../lib/state.svelte.js';
  import { when, word } from '../lib/format.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import Loading from '../lib/Loading.svelte';

  const tabs = ['all', 'blind', 'newer'];
  const params = new URLSearchParams(location.search);
  const initialTab = tabs.includes(params.get('tab')) ? params.get('tab') : 'all';

  let tab = $state(initialTab);
  let q = $state(params.get('q') ?? '');
  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let requestId = 0;

  async function load() {
    const current = ++requestId;
    try {
      const json = await apiGet('/api/services');
      if (current !== requestId) return;
      data = json;
      error = '';
    } catch (e) {
      if (current !== requestId) return;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      if (current === requestId) loading = false;
    }
  }

  $effect(() => {
    app.refreshTick;
    load();
  });

  onMount(() => {
    setTitle('Services');
  });

  function syncQuery() {
    replaceQuery({ tab: tab === 'all' ? null : tab, q: q.trim() });
  }

  function setTab(next) {
    tab = next;
    syncQuery();
  }

  function onSearch(event) {
    q = event.currentTarget.value;
    syncQuery();
  }

  const services = $derived(data?.services ?? []);
  const blindCount = $derived(services.filter((s) => s.blind).length);
  const newerCount = $derived(services.filter((s) => s.newer).length);

  const shown = $derived.by(() => {
    const needle = q.trim().toLowerCase();
    return services.filter(
      (s) =>
        (tab !== 'blind' || s.blind) &&
        (tab !== 'newer' || s.newer) &&
        (needle === '' || s.key.toLowerCase().includes(needle) || s.name.toLowerCase().includes(needle)),
    );
  });
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <h1>Services</h1>
  <p class="lede">Ce que Dozy voit, et ce qui lui manque pour juger.</p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <form class="find" role="search" onsubmit={(event) => event.preventDefault()}>
    <input
      type="search"
      value={q}
      oninput={onSearch}
      placeholder="Chercher un service…"
      aria-label="Chercher un service"
    />
    <button class="btn" type="submit">Chercher</button>
  </form>

  <nav class="tabs" aria-label="Filtres">
    <button type="button" aria-current={tab === 'all' ? 'page' : undefined} onclick={() => setTab('all')}>
      Tous ({services.length})
    </button>
    <button type="button" aria-current={tab === 'blind' ? 'page' : undefined} onclick={() => setTab('blind')}>
      Angles morts ({blindCount})
    </button>
    <button type="button" aria-current={tab === 'newer' ? 'page' : undefined} onclick={() => setTab('newer')}>
      Nouvelles versions ({newerCount})
    </button>
  </nav>

  {#if shown.length === 0}
    <div class="empty">
      <b>Aucun service ici</b>
      Aucun service ne correspond à ce filtre.
    </div>
  {:else}
    <table>
      <thead>
        <tr><th>Service</th><th>État</th><th>Preuve de santé</th><th>Source des notes</th></tr>
      </thead>
      <tbody>
        {#each shown as s (s.key)}
          <tr>
            <td>
              <b><Link href={`/service/${s.key}`}>{s.name}</Link></b>
              <span class="sub mono">{s.image_ref}</span>
              {#if s.newer}
                <span class="pill warn">{s.newer} disponible</span>
              {/if}
            </td>
            <td><span class="pill">{word(s.state)}</span></td>
            <td data-l="Preuve">
              {#if s.proof === 'probe'}
                Sonde HTTP
              {:else if s.proof === 'healthcheck'}
                Healthcheck
              {:else}
                <span class="pill warn">Aucune</span>
              {/if}
            </td>
            <td data-l="Notes" class="mono">
              {#if s.repo}
                {s.repo}
              {:else if s.source_kind === 'local'}
                Image bâtie ici
              {:else if s.source_kind === 'pinned'}
                Image figée
              {:else if s.source_kind === 'none'}
                <span class="pill warn">Aucune trouvée</span>
              {:else}
                <span class="pill warn">À déclarer</span>
              {/if}
              {#if s.checked_at}
                <span class="sub">revu {when(s.checked_at)}</span>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
  <p class="note more">Ouvre un service pour voir son journal et changer ses réglages.</p>
{/if}
