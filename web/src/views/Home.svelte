<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { when } from '../lib/format.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Loading from '../lib/Loading.svelte';
  import Night from '../lib/Night.svelte';
  import DeployTable from '../lib/DeployTable.svelte';
  import UpdateTable from '../lib/UpdateTable.svelte';
  import Link from '../lib/Link.svelte';
  import Pill from '../lib/Pill.svelte';

  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let requestingCheck = $state(false);
  let holding = $state(null);
  let requestId = 0;

  async function load() {
    const id = ++requestId;
    try {
      const json = await apiGet('/api/home');
      if (id !== requestId) return;
      data = json;
      error = '';
    } catch (e) {
      if (id !== requestId) return;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      if (id === requestId) loading = false;
    }
  }

  $effect(() => {
    app.refreshTick;
    load();
  });

  onMount(() => {
    setTitle('La relève');
  });

  async function checkNow() {
    if (requestingCheck) return;
    requestingCheck = true;
    try {
      await apiPost('/api/check');
      triggerRefresh(0);
      toast('Vérification lancée.');
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      requestingCheck = false;
    }
  }

  async function hold(id) {
    holding = id;
    try {
      await apiPost(`/api/update/${id}/hold`);
      toast('Mise à jour gardée en attente.');
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      holding = null;
    }
  }

  const checking = $derived(Boolean(data?.checking || requestingCheck));
  const attentionCount = $derived((data?.attention?.length ?? 0) + (data?.failed_deploys ?? 0));
  const blindLabel = (item) => {
    if (!item.proof && !item.notes) return 'Ni sonde ni notes';
    if (!item.proof) return 'Aucune sonde';
    return 'Aucunes notes trouvées';
  };
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <div class="title">
    <h1>La relève de ce matin</h1>
    {#if attentionCount === 0}
      <span class="pill pos">Rien à régler</span>
    {:else}
      <span class="pill warn">{attentionCount} à regarder</span>
    {/if}
    <span class="grow"></span>
    <button class="btn" type="button" disabled={checking} onclick={checkNow}>
      {#if checking}Vérification en cours…{:else}Vérifier maintenant{/if}
    </button>
  </div>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}
  {#if data.check}
    <p class="note">Vérifié à {when(data.check.at)} : {data.check.report}</p>
  {/if}
  <p class="lede">
    {#if data.recent.seen === 0}
      Aucune mise à jour vue depuis 24 h.
    {:else}
      {data.recent.seen} mise(s) à jour depuis 24 h.
    {/if}
  </p>

  <div class="stack">
    {#if data.attention.length > 0}
      <section class="card">
        <header><h2>À regarder</h2></header>
        {#each data.attention as item (item.id)}
          <article class="need">
            <div>
              <Pill status={item.status} />
              <h3>{item.name} {item.version}</h3>
              <p>{item.reason}</p>
            </div>
            <div class="btns">
              <Link href={`/update/${item.id}`} class="btn">
                {#if item.status === 'pending'}Voir et décider{:else}Voir la preuve{/if}
              </Link>
              {#if item.status === 'pending'}
                <button
                  class="btn"
                  type="button"
                  disabled={holding === item.id}
                  onclick={() => hold(item.id)}
                >
                  {#if holding === item.id}En attente…{:else}Garder en attente{/if}
                </button>
              {/if}
            </div>
          </article>
        {/each}
      </section>
    {/if}

    {#if data.deploys.length > 0}
      <section class="card">
        <header><h2>Déploiements</h2><span>3 derniers jours</span></header>
        <DeployTable deploys={data.deploys} />
      </section>
    {/if}

    {#if data.scheduled.length > 0}
      <section class="card">
        <header><h2>Prévues à la prochaine passe</h2><span>Elles s’appliqueront toutes seules</span></header>
        <UpdateTable updates={data.scheduled} />
      </section>
    {/if}

    <dl class="kpis">
      <div><dt>Vues</dt><dd>{data.recent.seen}</dd><small>depuis 24 h</small></div>
      <div>
        <dt>Saines</dt>
        <dd>{data.recent.ok}</dd>
        <small>et {data.recent.untested} non testée(s)</small>
      </div>
      <div>
        <dt>En surveillance</dt>
        <dd>{data.recent.watching}</dd>
        <small>verdict à venir</small>
      </div>
      <div class={data.recent.failed > 0 ? 'bad' : undefined}>
        <dt>Échecs</dt>
        <dd>{data.recent.failed}</dd>
        <small>{data.recent.rolled_back} revenu(s) en arrière</small>
      </div>
    </dl>

    <div class="cols">
      <Night night={data.night} />
      <section class="card">
        <header><h2>Angles morts</h2><span>Ce qui empêche de juger, revu chaque jour</span></header>
        {#if data.blind.first.length === 0}
          <p>Aucun : chaque service a une preuve de santé, et des notes quand il y en a.</p>
        {:else}
          <dl class="kv">
            {#each data.blind.first as item (item.name)}
              <div>
                <dt>{item.name}</dt>
                <dd><span class="pill warn">{blindLabel(item)}</span></dd>
              </div>
            {/each}
          </dl>
          <p class="more"><Link href="/services?tab=blind" class="btn">Voir les {data.blind.total}</Link></p>
        {/if}
      </section>
    </div>

    <section class="card">
      <header><h2>Verdicts de ce matin</h2><span>Fenêtres terminées depuis 24 h</span></header>
      {#if data.verdicts.length === 0}
        <div class="empty">
          <b>Aucun verdict encore</b>
          Le premier tombe à la fin de la fenêtre de surveillance.
        </div>
      {:else}
        <UpdateTable updates={data.verdicts} />
      {/if}
    </section>
  </div>
{/if}
