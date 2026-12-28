<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, navigate, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { nameOf } from '../lib/format.js';
  import Link from '../lib/Link.svelte';

  let { project, service } = $props();

  const key = $derived(`${project}/${service}`);
  const apiBase = $derived(`/api/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);
  const pageBase = $derived(`/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);
  const name = $derived(nameOf(key));

  let ready = $state(false);
  let error = $state('');
  let restarting = $state(false);

  onMount(async () => {
    setTitle('Redémarrer');
    try {
      // Any read gives us the frame's token, which the restart request must send back.
      await apiGet('/api/settings');
      ready = true;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  });

  async function confirm() {
    if (restarting || !ready) return;
    restarting = true;
    error = '';
    try {
      await apiPost(`${apiBase}/restart`);
      toast(`Redémarrage de ${name} lancé.`);
      triggerRefresh(0);
      navigate(pageBase);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      restarting = false;
    }
  }
</script>

<h1>Redémarrer {name} ?</h1>
<p class="lede">
  Le service sera coupé quelques secondes. S’il porte le réseau d’autres conteneurs, ils redémarrent aussi.
</p>
{#if error}
  <p class="alert" role="alert">{error}</p>
{/if}
<div class="btns actions">
  <button class="btn primary" type="button" disabled={restarting || !ready} onclick={confirm}>
    {#if restarting}Redémarrage…{:else}Redémarrer{/if}
  </button>
  <Link href={pageBase} class="btn">Annuler</Link>
</div>
