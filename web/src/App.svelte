<script>
  import { onMount } from 'svelte';
  import { app, startStream } from './lib/state.svelte.js';
  import { when } from './lib/format.js';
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

  const nav = [
    { href: '/', label: 'La relève', icon: 'home' },
    { href: '/updates', label: 'Mises à jour', icon: 'list' },
    { href: '/services', label: 'Services', icon: 'box' },
    { href: '/settings', label: 'Réglages', icon: 'gear' },
  ];

  const active = $derived.by(() => {
    const name = app.route.name;
    if (name === 'home' || name === 'update') return '/';
    if (name === 'updates') return '/updates';
    if (name === 'services' || name === 'service' || name === 'restart') return '/services';
    if (name === 'settings') return '/settings';
    return '/';
  });

  const liveLabel = $derived(app.connected ? 'En direct' : app.everConnected ? 'Reconnexion…' : 'Connexion…');
  const mobileLabel = $derived(app.connected ? 'En direct' : app.everConnected ? 'Hors ligne' : 'Connexion…');
  const offline = $derived(!app.connected && app.everConnected);

  onMount(() => startStream());
</script>

<div class="frame">
  <div class="brand">
    <img src="/assets/owl.svg" alt="" width="30" height="30" />Dozy
    <span class={app.connected ? 'mobile-live' : 'mobile-live down'} title="Flux temps réel">
      <i class="dot" aria-hidden="true"></i>{mobileLabel}
    </span>
  </div>
  <div class="top">
    <span class="stamp">
      {#if app.shell.checked_at}Dernier passage à {when(app.shell.checked_at)}{:else}Aucun passage encore{/if}
    </span>
    <span class="stamp">
      {#if app.shell.update_at}Mises à jour chaque jour à {app.shell.update_at}{:else}Observateur : Dozy ne modifie rien{/if}
    </span>
    <span class={app.connected ? 'stamp live' : 'stamp live down'} title="Les changements arrivent par le flux temps réel">
      <i class="dot" aria-hidden="true"></i>{liveLabel}
    </span>
  </div>
  <nav class="side" aria-label="Principal">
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
      <p class="banner" role="status">Flux coupé, données peut-être périmées — reconnexion…</p>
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
<nav class="tabbar" aria-label="Principal">
  {#each nav as item (item.href)}
    <Link href={item.href} current={active === item.href}>
      <Icon name={item.icon} />
      {item.label}
    </Link>
  {/each}
</nav>
<Toast />
