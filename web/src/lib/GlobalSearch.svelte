<script>
  import { apiGet, app, navigate } from './state.svelte.js';
  import { searchServices, searchUpdates } from './search.js';
  import { t } from './i18n.svelte.js';
  import Icon from './Icon.svelte';
  import Pill from './Pill.svelte';

  let q = $state('');
  let open = $state(false);
  let loading = $state(false);
  let error = $state('');
  let services = $state([]);
  let updates = $state([]);
  let active = $state(-1);
  let input = $state(null);
  let root = $state(null);
  // Refetch at most once a minute, and sooner when the live feed says
  // something changed since the last fetch.
  let fetchedAt = 0;
  let fetchedTick = -1;

  const foundServices = $derived(searchServices(services, q));
  const foundUpdates = $derived(searchUpdates(updates, q));
  const results = $derived([
    ...foundServices.map((s) => ({ kind: 'service', href: `/service/${s.key}`, item: s })),
    ...foundUpdates.map((u) => ({ kind: 'update', href: `/update/${u.id}`, item: u })),
  ]);
  const showPanel = $derived(open && q.trim() !== '');

  async function load() {
    if (loading) return;
    if (Date.now() - fetchedAt < 60_000 && fetchedTick === app.refreshTick) return;
    loading = true;
    error = '';
    try {
      const [serviceData, updateData] = await Promise.all([apiGet('/api/services'), apiGet('/api/updates')]);
      services = serviceData.services ?? [];
      updates = updateData.updates ?? [];
      fetchedAt = Date.now();
      fetchedTick = app.refreshTick;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  function onFocus() {
    open = true;
    load();
  }

  function close() {
    open = false;
    active = -1;
  }

  function go(href) {
    close();
    q = '';
    input?.blur();
    navigate(href);
  }

  function onKeydown(event) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (results.length === 0) return;
      event.preventDefault();
      open = true;
      const step = event.key === 'ArrowDown' ? 1 : -1;
      active = (active + step + results.length) % results.length;
    } else if (event.key === 'Enter') {
      const target = results[active] ?? results[0];
      if (target) {
        event.preventDefault();
        go(target.href);
      }
    } else if (event.key === 'Escape') {
      close();
      input?.blur();
    }
  }

  function onWindowKeydown(event) {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      input?.focus();
      input?.select();
    }
  }

  function onWindowPointerdown(event) {
    if (open && root && !root.contains(event.target)) close();
  }

  const laneLabel = (lane) =>
    lane === 'auto' || lane === 'ask' || lane === 'never' ? t(`settings.lane.${lane}`) : lane;
</script>

<svelte:window onkeydown={onWindowKeydown} onpointerdown={onWindowPointerdown} />

<div class="gsearch" bind:this={root}>
  <div class="search">
    <Icon name="search" />
    <input
      bind:this={input}
      type="search"
      value={q}
      oninput={(event) => {
        q = event.currentTarget.value;
        active = -1;
        open = true;
        load();
      }}
      onfocus={onFocus}
      onkeydown={onKeydown}
      placeholder={t('app.search.placeholder')}
      aria-label={t('app.search.label')}
      role="combobox"
      aria-expanded={showPanel}
      aria-controls="gsearch-results"
      aria-activedescendant={active >= 0 ? `gsearch-option-${active}` : undefined}
      autocomplete="off"
      spellcheck="false"
    />
    <kbd aria-hidden="true">⌘K</kbd>
  </div>
  {#if showPanel}
    <div class="gsearch-panel" id="gsearch-results" role="listbox" aria-label={t('app.search.label')}>
      {#if loading && results.length === 0}
        <p class="gsearch-note">{t('app.search.loading')}</p>
      {:else if error}
        <p class="gsearch-note" role="alert">{error}</p>
      {:else if results.length === 0}
        <p class="gsearch-note">{t('app.search.empty', { query: q.trim() })}</p>
      {:else}
        {#if foundServices.length > 0}
          <p class="gsearch-head">{t('app.search.services')}</p>
          {#each foundServices as s, i (s.key)}
            <button
              type="button"
              role="option"
              id={`gsearch-option-${i}`}
              aria-selected={active === i}
              class={{ active: active === i }}
              onmouseenter={() => (active = i)}
              onclick={() => go(`/service/${s.key}`)}
            >
              <span class="gsearch-name">{s.name}</span>
              <span class="gsearch-sub mono">{s.key}</span>
              {#if s.lane}<span class="pill">{laneLabel(s.lane)}</span>{/if}
              {#if s.newer}<span class="pill warn">{t('services.newer_available', { version: s.newer })}</span>{/if}
            </button>
          {/each}
        {/if}
        {#if foundUpdates.length > 0}
          <p class="gsearch-head">{t('app.search.updates')}</p>
          {#each foundUpdates as u, i (u.id)}
            <button
              type="button"
              role="option"
              id={`gsearch-option-${foundServices.length + i}`}
              aria-selected={active === foundServices.length + i}
              class={{ active: active === foundServices.length + i }}
              onmouseenter={() => (active = foundServices.length + i)}
              onclick={() => go(`/update/${u.id}`)}
            >
              <span class="gsearch-name">{u.name}</span>
              <span class="gsearch-sub mono">{u.version}</span>
              <Pill status={u.status} />
            </button>
          {/each}
        {/if}
      {/if}
    </div>
  {/if}
</div>
