<script>
  import { onMount } from 'svelte';
  import { apiGet, app, replaceQuery, setTitle } from '../lib/state.svelte.js';
  import { when, word } from '../lib/format.js';
  import { t } from '../lib/i18n.svelte.js';
  import { filterSortServices } from '../lib/search.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import Loading from '../lib/Loading.svelte';

  const tabs = ['all', 'blind', 'newer'];
  const lanes = ['all', 'auto', 'ask', 'never'];
  const sorts = ['name', 'lane', 'newer'];
  const params = new URLSearchParams(location.search);
  const initialTab = tabs.includes(params.get('tab')) ? params.get('tab') : 'all';

  let tab = $state(initialTab);
  let lane = $state(lanes.includes(params.get('lane')) ? params.get('lane') : 'all');
  let sort = $state(sorts.includes(params.get('sort')) ? params.get('sort') : 'name');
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
    setTitle(t('services.title'));
  });

  function syncQuery() {
    replaceQuery({
      tab: tab === 'all' ? null : tab,
      lane: lane === 'all' ? null : lane,
      sort: sort === 'name' ? null : sort,
      q: q.trim(),
    });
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
  const laneCount = (value) => services.filter((s) => s.lane === value).length;
  const laneLabel = (value) =>
    value === 'auto' || value === 'ask' || value === 'never' ? t(`settings.lane.${value}`) : value;

  const shown = $derived.by(() => {
    const needle = q.trim().toLowerCase();
    const filtered = services.filter(
      (s) =>
        (tab !== 'blind' || s.blind) &&
        (tab !== 'newer' || s.newer) &&
        (needle === '' ||
          s.key.toLowerCase().includes(needle) ||
          s.name.toLowerCase().includes(needle) ||
          (s.image_ref ?? '').toLowerCase().includes(needle)),
    );
    return filterSortServices(filtered, { lane, sort });
  });
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <h1>{t('services.title')}</h1>
  <p class="lede">{t('services.lede')}</p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <form class="find" role="search" onsubmit={(event) => event.preventDefault()}>
    <input
      type="search"
      value={q}
      oninput={onSearch}
      placeholder={t('services.search_placeholder')}
      aria-label={t('services.search_label')}
    />
    <button class="btn" type="submit">{t('services.search_button')}</button>
  </form>

  <div class="list-controls">
    <label>
      {t('services.lane_filter_label')}
      <select
        value={lane}
        onchange={(event) => {
          lane = event.currentTarget.value;
          syncQuery();
        }}
      >
        <option value="all">{t('services.lane_all', { count: services.length })}</option>
        {#each ['auto', 'ask', 'never'] as value (value)}
          <option {value}>{t('services.lane_option', { lane: laneLabel(value), count: laneCount(value) })}</option>
        {/each}
      </select>
    </label>
    <label>
      {t('services.sort_label')}
      <select
        value={sort}
        onchange={(event) => {
          sort = event.currentTarget.value;
          syncQuery();
        }}
      >
        <option value="name">{t('services.sort_name')}</option>
        <option value="lane">{t('services.sort_lane')}</option>
        <option value="newer">{t('services.sort_newer')}</option>
      </select>
    </label>
  </div>

  <nav class="tabs" aria-label={t('services.filters_label')}>
    <button type="button" aria-current={tab === 'all' ? 'page' : undefined} onclick={() => setTab('all')}>
      {t('services.tab_all', { count: services.length })}
    </button>
    <button type="button" aria-current={tab === 'blind' ? 'page' : undefined} onclick={() => setTab('blind')}>
      {t('services.tab_blind', { count: blindCount })}
    </button>
    <button type="button" aria-current={tab === 'newer' ? 'page' : undefined} onclick={() => setTab('newer')}>
      {t('services.tab_newer', { count: newerCount })}
    </button>
  </nav>

  {#if shown.length === 0}
    <div class="empty">
      <b>{t('services.empty_title')}</b>
      {t('services.empty_text')}
    </div>
  {:else}
    <table>
      <thead>
        <tr><th>{t('services.col_service')}</th><th>{t('services.col_lane')}</th><th>{t('services.col_state')}</th><th>{t('services.col_proof')}</th><th>{t('services.col_notes')}</th></tr>
      </thead>
      <tbody>
        {#each shown as s (s.key)}
          <tr>
            <td>
              <b><Link href={`/service/${s.key}`}>{s.name}</Link></b>
              <span class="sub mono">{s.image_ref}</span>
              {#if s.newer}
                <span class="pill warn">{t('services.newer_available', { version: s.newer })}</span>
              {/if}
            </td>
            <td data-l={t('services.col_lane')}><span class="pill">{laneLabel(s.lane)}</span></td>
            <td><span class="pill">{word(s.state)}</span></td>
            <td data-l={t('services.proof_label')}>
              {#if s.proof === 'probe'}
                {t('services.proof_probe')}
              {:else if s.proof === 'healthcheck'}
                {t('services.proof_healthcheck')}
              {:else}
                <span class="pill warn">{t('services.proof_none')}</span>
              {/if}
            </td>
            <td data-l={t('services.notes_label')} class="mono">
              {#if s.repo}
                {s.repo}
              {:else if s.source_kind === 'local'}
                {t('services.notes_local')}
              {:else if s.source_kind === 'pinned'}
                {t('services.notes_pinned')}
              {:else if s.source_kind === 'none'}
                <span class="pill warn">{t('services.notes_none')}</span>
              {:else}
                <span class="pill warn">{t('services.notes_undeclared')}</span>
              {/if}
              {#if s.checked_at}
                <span class="sub">{t('services.checked_at', { time: when(s.checked_at) })}</span>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
  <p class="note more">{t('services.footer_note')}</p>
{/if}
