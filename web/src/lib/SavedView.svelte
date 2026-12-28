<script>
  import { onMount } from 'svelte';
  import { apiGet, app, clearSaved, navigate } from './state.svelte.js';
  import { t } from './i18n.svelte.js';

  // The CSRF token is random per process: a different one proves Dozy restarted.
  const initialToken = app.shell?.csrf ?? null;
  let sawOffline = $state(false);

  function back() {
    const target = app.saved?.back ?? '/';
    clearSaved();
    navigate(target);
  }

  const message = $derived(
    sawOffline || !app.connected ? t('common.saved.restartingReconnect') : t('common.saved.restartingApply'),
  );

  onMount(() => {
    let stopped = false;
    let timer = null;
    async function check() {
      if (stopped) return;
      try {
        const json = await apiGet('/api/settings');
        if (stopped) return;
        const token = json?.shell?.csrf;
        if (sawOffline || (initialToken && token && token !== initialToken)) {
          back();
          return;
        }
      } catch {
        if (stopped) return;
        sawOffline = true;
      }
      timer = setTimeout(check, sawOffline ? 700 : 500);
    }
    timer = setTimeout(check, 500);
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });
</script>

<h1>{t('common.saved.title')}</h1>
<p class="lede" role="status">{message} {app.saved?.note ?? ''}</p>
<p class="more"><button class="btn" type="button" onclick={back}>{t('common.saved.backNow')}</button></p>
