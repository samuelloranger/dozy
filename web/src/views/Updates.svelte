<script>
  import { onMount } from 'svelte';
  import { apiGet, app, replaceQuery, setTitle } from '../lib/state.svelte.js';
  import { t } from '../lib/i18n.svelte.js';
  import DeployTable from '../lib/DeployTable.svelte';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Loading from '../lib/Loading.svelte';
  import UpdateTable from '../lib/UpdateTable.svelte';

  const tabs = [
    ['all', 'updates.tab_all'],
    ['pending', 'updates.tab_pending'],
    ['failed', 'updates.tab_failed'],
    ['watching', 'updates.tab_watching'],
    ['ok', 'updates.tab_ok'],
    ['deploys', 'updates.tab_deploys'],
  ];

  const params = new URLSearchParams(location.search);
  const initialTab = tabs.some(([key]) => key === params.get('tab')) ? params.get('tab') : 'all';

  let tab = $state(initialTab);
  let q = $state(params.get('q') ?? '');
  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let requestId = 0;

  async function load() {
    const current = ++requestId;
    try {
      const json = await apiGet('/api/updates');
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
    setTitle(t('updates.title'));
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

  const shown = $derived.by(() => {
    if (!data || tab === 'deploys') return [];
    const needle = q.trim().toLowerCase();
    return data.updates.filter(
      (u) =>
        (tab === 'all' || u.status === tab) &&
        (needle === '' || u.key.toLowerCase().includes(needle) || u.name.toLowerCase().includes(needle)),
    );
  });

  const count = $derived(tab === 'deploys' ? (data?.deploys?.length ?? 0) : shown.length);
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <h1>{t('updates.title')}</h1>
  <p class="lede">
    {t(tab === 'deploys' ? 'updates.count_deploys' : 'updates.count_results', { count })}
  </p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <form class="find" role="search" onsubmit={(event) => event.preventDefault()}>
    <input
      type="search"
      value={q}
      oninput={onSearch}
      placeholder={t('updates.search_placeholder')}
      aria-label={t('updates.search_label')}
    />
    <button class="btn" type="submit">{t('updates.search_button')}</button>
  </form>

  <nav class="tabs" aria-label={t('updates.filters_label')}>
    {#each tabs as [key, label] (key)}
      <button type="button" aria-current={tab === key ? 'page' : undefined} onclick={() => setTab(key)}>
        {t(label)}
      </button>
    {/each}
  </nav>

  {#if tab === 'deploys'}
    {#if data.deploys.length === 0}
      <div class="empty">
        <b>{t('updates.deploys_empty_title')}</b>
        {t('updates.deploys_empty_text')}
      </div>
    {:else}
      <DeployTable deploys={data.deploys} />
    {/if}
  {:else if shown.length === 0}
    <div class="empty">
      <b>{t('updates.empty_title')}</b>
      {t('updates.empty_text')}
    </div>
  {:else}
    <UpdateTable updates={shown} />
  {/if}
{/if}
