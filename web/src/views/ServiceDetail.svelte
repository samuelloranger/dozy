<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, navigate, setSaved, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { word } from '../lib/format.js';
  import ConfirmDialog from '../lib/ConfirmDialog.svelte';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import Loading from '../lib/Loading.svelte';
  import Pill from '../lib/Pill.svelte';

  let { project, service } = $props();

  const key = $derived(`${project}/${service}`);
  const apiBase = $derived(`/api/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);
  const pageBase = $derived(`/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);

  const lanes = [
    ['auto', 'Appliquer toute seule'],
    ['ask', 'Attendre mon OK'],
    ['never', 'Ne jamais toucher'],
  ];

  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let waitingForCheck = $state(false);
  let saving = $state(false);
  let bumping = $state(false);
  let bumpError = $state('');
  let bumpDialog = $state(null);
  let formError = $state('');
  let formLoaded = false;
  let form = $state({ lane: 'ask', probe: '', notes: '', min_age: '' });
  let requestId = 0;

  async function load() {
    const current = ++requestId;
    try {
      const json = await apiGet(apiBase);
      if (current !== requestId) return;
      const wasWaiting = waitingForCheck;
      data = json;
      error = '';
      setTitle(json.name);
      if (wasWaiting && !json.checking) {
        waitingForCheck = false;
        toast('Vérification terminée.');
      }
      if (!formLoaded) {
        form.lane = json.settings.lane;
        form.probe = json.settings.probe;
        form.notes = json.settings.notes;
        form.min_age = json.settings.min_age;
        formLoaded = true;
      }
    } catch (e) {
      if (current !== requestId) return;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      if (current === requestId) loading = false;
    }
  }

  $effect(() => {
    app.refreshTick;
    key;
    load();
  });

  onMount(() => {
    setTitle('Service');
  });

  const checking = $derived(Boolean(data?.checking || waitingForCheck));

  async function checkNow() {
    if (checking) return;
    waitingForCheck = true;
    try {
      await apiPost(`${apiBase}/check`);
      triggerRefresh(0);
    } catch (e) {
      waitingForCheck = false;
      toast(e instanceof Error ? e.message : String(e), 'error');
    }
  }

  function askBump() {
    if (!data?.newer || bumping) return;
    const major = data.newer.major
      ? ' Version majeure : lis les notes avant, une base de données ne change pas de version majeure en changeant seulement le tag.'
      : '';
    bumpDialog = {
      tag: data.newer.latest,
      title: `Passer ${data.name} à ${data.newer.latest} ?`,
      text:
        `Le tag passera de ${data.newer.current} à ${data.newer.latest} dans le fichier compose, ` +
        `l’image sera téléchargée et le service recréé. Une sauvegarde sera faite avant si nécessaire.${major}`,
      confirmLabel: bumping ? 'Téléchargement…' : `Passer à ${data.newer.latest}`,
    };
  }

  async function confirmBump() {
    const tag = bumpDialog?.tag;
    if (!tag || bumping) return;
    bumpDialog = null;
    bumping = true;
    bumpError = '';
    try {
      const result = await apiPost(`${apiBase}/bump`, { tag });
      toast(`Passage à ${tag} lancé.`);
      triggerRefresh(0);
      if (result?.id) navigate(`/update/${result.id}`);
    } catch (e) {
      bumpError = e instanceof Error ? e.message : String(e);
      toast(bumpError, 'error');
    } finally {
      bumping = false;
    }
  }

  async function save(event) {
    event.preventDefault();
    if (saving) return;
    saving = true;
    formError = '';
    try {
      const result = await apiPost(`${apiBase}/settings`, {
        lane: form.lane,
        probe: form.probe,
        notes: form.notes,
        min_age: form.min_age,
      });
      setSaved(result?.note ?? '', pageBase);
    } catch (e) {
      formError = e instanceof Error ? e.message : String(e);
    } finally {
      saving = false;
    }
  }
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <p class="crumb"><Link href="/services">Services</Link></p>
  <ErrorBox message={error} retry={load} />
{:else}
  <p class="crumb"><Link href="/services">Services</Link> / {data.name}</p>
  <div class="title">
    <h1>{data.name}</h1>
    <span class="pill">{word(data.state)}</span>
  </div>
  <p class="lede mono">{data.image_ref}</p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <div class="btns actions">
    <button class="btn primary" type="button" disabled={checking} onclick={checkNow}>
      {#if checking}Vérification…{:else}Vérifier ce service{/if}
    </button>
    <Link href={`${pageBase}/restart`} class="btn">Redémarrer</Link>
  </div>

  <div class="stack">
    {#if data.pending}
      <section class="card">
        <header>
          <h2>Une mise à jour attend</h2>
          <Pill status="pending" />
        </header>
        <p>{data.pending.reason}</p>
        {#if data.pending.error}
          <p class="alert" role="alert">{data.pending.error}</p>
        {/if}
        <p class="more"><Link href={`/update/${data.pending.id}`} class="btn">Voir et appliquer</Link></p>
      </section>
    {/if}

    {#if data.newer}
      <section class="card">
        <header>
          <h2>Nouvelle version</h2>
          <span>Tag fixé dans le compose</span>
        </header>
        <p>
          <span class="mono">{data.newer.current}</span> →
          <span class="mono">{data.newer.latest}</span>. Dozy change le tag dans le fichier compose et recrée le
          service.
        </p>
        {#if data.newer.major}
          <p class="alert">
            Version majeure : lis les notes avant. Une base de données ne change pas de version majeure en changeant
            seulement le tag.
          </p>
        {/if}
        {#if bumpError}
          <p class="alert" role="alert">{bumpError}</p>
        {/if}
        <div class="btns actions">
          <button class="btn primary" type="button" disabled={bumping} onclick={askBump}>
            {#if bumping}Téléchargement…{:else}Passer à {data.newer.latest}{/if}
          </button>
          {#if data.pending}
            <Link href={`/update/${data.pending.id}`} class="btn">Voir la mise à jour</Link>
          {/if}
        </div>
      </section>
    {/if}

    <section class="card">
      <header>
        <h2>Réglages de ce service</h2>
        <span>Enregistrés dans overrides.toml</span>
      </header>
      <form onsubmit={save}>
        <div class="f">
          <label for="lane">Quand une image arrive</label>
          <select id="lane" name="lane" bind:value={form.lane}>
            {#each lanes as [value, text] (value)}
              <option {value}>{text}</option>
            {/each}
          </select>
        </div>
        <div class="f">
          <label for="probe">Sonde HTTP</label>
          <input id="probe" name="probe" bind:value={form.probe} spellcheck="false" autocomplete="off" />
          <span class="note">Adresse qui doit répondre pendant la surveillance. Vide : aucune.</span>
        </div>
        <div class="f">
          <label for="notes">Source des notes</label>
          <input id="notes" name="notes" bind:value={form.notes} spellcheck="false" autocomplete="off" />
          <span class="note">owner/repo sur GitHub.</span>
        </div>
        <div class="f">
          <label for="min_age">Laisser mûrir</label>
          <input id="min_age" name="min_age" bind:value={form.min_age} spellcheck="false" autocomplete="off" />
          <span class="note">Comme 3d ou 12h. Vide : le réglage général.</span>
        </div>
        {#if formError}
          <p class="alert" role="alert">{formError}</p>
        {/if}
        <button class="btn" type="submit" disabled={saving}>
          {#if saving}Enregistrement…{:else}Enregistrer{/if}
        </button>
      </form>
    </section>

    <section class="card">
      <header>
        <h2>Journal</h2>
        <span>200 dernières lignes</span>
      </header>
      {#if !data.logs}
        <p class="note">Rien à montrer.</p>
      {:else}
        <pre class="logs">{data.logs}</pre>
      {/if}
    </section>
  </div>

  {#if bumpDialog}
    <ConfirmDialog
      title={bumpDialog.title}
      text={bumpDialog.text}
      confirmLabel={bumpDialog.confirmLabel}
      onconfirm={confirmBump}
      oncancel={() => (bumpDialog = null)}
    />
  {/if}
{/if}
