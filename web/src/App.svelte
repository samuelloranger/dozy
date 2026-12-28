<script>
  import { onMount, untrack } from 'svelte';
  import { apiPost, app, setSaved, startStream } from './lib/state.svelte.js';
  import { when } from './lib/format.js';
  import { setLocale, t } from './lib/i18n.svelte.js';
  import GlobalSearch from './lib/GlobalSearch.svelte';
  import Icon from './lib/Icon.svelte';
  import Link from './lib/Link.svelte';
  import Toast from './lib/Toast.svelte';
  import SavedView from './lib/SavedView.svelte';
  import Home from './views/Home.svelte';
  import Updates from './views/Updates.svelte';
  import UpdateDetail from './views/UpdateDetail.svelte';
  import Services from './views/Services.svelte';
  import ServiceDetail from './views/ServiceDetail.svelte';
  import RestartService from './views/RestartService.svelte';
  import Settings from './views/Settings.svelte';

  const nav = $derived([
    { href: '/', label: t('app.nav.home'), icon: 'home' },
    { href: '/updates', label: t('app.nav.updates'), icon: 'list' },
    { href: '/services', label: t('app.nav.services'), icon: 'box' },
    { href: '/settings', label: t('app.nav.settings'), icon: 'gear' },
  ]);

  const active = $derived.by(() => {
    const name = app.route.name;
    if (name === 'home' || name === 'update') return '/';
    if (name === 'updates') return '/updates';
    if (name === 'services' || name === 'service' || name === 'restart') return '/services';
    if (name === 'settings') return '/settings';
    return '/';
  });

  const liveLabel = $derived(app.connected ? t('app.live') : app.everConnected ? t('app.reconnecting') : t('app.connecting'));
  const mobileLabel = $derived(app.connected ? t('app.live') : app.everConnected ? t('app.offline') : t('app.connecting'));
  const offline = $derived(!app.connected && app.everConnected);

  // Track only the server's language: setLocale reads i18n.locale, and tracking
  // that too would re-run this effect on every preview change in Settings and
  // immediately undo it.
  const serverLanguage = $derived(app.shell.language);
  $effect(() => {
    if (serverLanguage) untrack(() => setLocale(serverLanguage));
  });

  let updatingSelf = $state(false);
  let selfUpdateError = $state('');

  async function updateSelf() {
    if (updatingSelf) return;
    updatingSelf = true;
    selfUpdateError = '';
    try {
      const result = await apiPost('/api/settings/self-update/apply');
      setSaved(result?.note ?? '', '/settings');
    } catch (e) {
      selfUpdateError = e instanceof Error ? e.message : String(e);
    } finally {
      updatingSelf = false;
    }
  }

  onMount(() => startStream());
</script>

<div class="frame">
  <div class="brand">
    <img src="/assets/owl.svg" alt="" width="30" height="30" />Dozy
    <span class={app.connected ? 'mobile-live' : 'mobile-live down'} title={t('app.realtimeTitle')}>
      <i class="dot" aria-hidden="true"></i>{mobileLabel}
    </span>
  </div>
  <div class="top">
    <GlobalSearch />
    <span class="stamp">
      {#if app.shell.checked_at}{t('app.lastRun', { time: when(app.shell.checked_at) })}{:else}{t('app.noRunYet')}{/if}
    </span>
    <span class="stamp">
      {#if app.shell.update_at}{t('app.dailyUpdates', { time: app.shell.update_at })}{:else}{t('app.observer')}{/if}
    </span>
    <span class={app.connected ? 'stamp live' : 'stamp live down'} title={t('app.liveTitle')}>
      <i class="dot" aria-hidden="true"></i>{liveLabel}
    </span>
  </div>
  <nav class="side" aria-label={t('app.navAria')}>
    {#each nav as item (item.href)}
      <Link href={item.href} current={active === item.href}>
        <Icon name={item.icon} />
        {item.label}
        {#if item.href === '/' && app.shell.needs > 0}
          <span class="count">{app.shell.needs}</span>
        {/if}
      </Link>
    {/each}
  </nav>
  <main class="sheet" id="view" tabindex="-1">
    {#if offline}
      <p class="banner" role="status">{t('app.offlineBanner')}</p>
    {/if}
    {#if app.shell.self_update?.available}
      <p class="banner" role="status">
        {t('app.selfUpdate.banner', { latest: app.shell.self_update.available, current: app.shell.self_update.current })}
        <a href={`https://github.com/samuelloranger/dozy/releases/tag/${app.shell.self_update.available}`} target="_blank" rel="noreferrer">
          {t('app.selfUpdate.notes')}
        </a>
        <button class="btn" type="button" onclick={updateSelf} disabled={updatingSelf}>
          {#if updatingSelf}{t('app.selfUpdate.updating')}{:else}{t('app.selfUpdate.update')}{/if}
        </button>
        {#if selfUpdateError}<span role="alert">{selfUpdateError}</span>{/if}
      </p>
    {/if}
    {#key app.route.full}
      {#if app.saved}
        <SavedView />
      {:else if app.route.name === 'home'}
        <Home />
      {:else if app.route.name === 'updates'}
        <Updates />
      {:else if app.route.name === 'update'}
        <UpdateDetail id={app.route.id} />
      {:else if app.route.name === 'services'}
        <Services />
      {:else if app.route.name === 'service'}
        <ServiceDetail project={app.route.project} service={app.route.service} />
      {:else if app.route.name === 'restart'}
        <RestartService project={app.route.project} service={app.route.service} />
      {:else if app.route.name === 'settings'}
        <Settings />
      {:else}
        <Home />
      {/if}
    {/key}
  </main>
</div>
<nav class="tabbar" aria-label={t('app.navAria')}>
  {#each nav as item (item.href)}
    <Link href={item.href} current={active === item.href}>
      <Icon name={item.icon} />
      {item.label}
    </Link>
  {/each}
</nav>
<Toast />
