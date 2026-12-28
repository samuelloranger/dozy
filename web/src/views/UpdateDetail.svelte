<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { when, word } from '../lib/format.js';
  import ConfirmDialog from '../lib/ConfirmDialog.svelte';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import Loading from '../lib/Loading.svelte';
  import Pill from '../lib/Pill.svelte';

  let { id } = $props();
  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let acting = $state(null);
  let dialog = $state(null);
  let requestId = 0;

  async function load() {
    const current = ++requestId;
    try {
      const json = await apiGet(`/api/update/${id}`);
      if (current !== requestId) return;
      data = json;
      error = '';
      setTitle(json.name);
    } catch (e) {
      if (current !== requestId) return;
      error = e instanceof Error ? e.message : String(e);
    } finally {
      if (current === requestId) loading = false;
    }
  }

  $effect(() => {
    app.refreshTick;
    id;
    load();
  });

  onMount(() => {
    setTitle('Mise à jour');
  });

  function can(action) {
    return data?.actions?.includes(action) ?? false;
  }

  const messages = {
    hold: 'Mise à jour gardée en attente.',
    release: 'Mise à jour reproposée.',
    backup: 'Sauvegarde lancée. La mise à jour suivra.',
    apply: 'Application lancée. La page suit l’avancement.',
    rollback: 'Retour en arrière lancé.',
  };

  async function perform(action) {
    dialog = null;
    acting = action;
    try {
      await apiPost(`/api/update/${id}/${action}`);
      toast(messages[action] ?? 'Action envoyée.');
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      acting = null;
    }
  }

  function run(action) {
    if (action === 'apply' || action === 'backup') {
      dialog = {
        action,
        title: `Appliquer ${data.name} ${data.version} ?`,
        text: 'La nouvelle image remplace celle qui roule. Une migration de données ne se défait pas avec l’image.',
        confirmLabel: action === 'backup' ? 'Sauvegarder puis appliquer' : 'Appliquer cette version',
      };
      return;
    }
    if (action === 'rollback') {
      dialog = {
        action,
        title: `Revenir en arrière sur ${data.name} ?`,
        text: 'L’ancienne image est rétablie et la nouvelle est gardée en attente.',
        confirmLabel: 'Revenir en arrière',
      };
      return;
    }
    perform(action);
  }
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <p class="crumb"><Link href="/">La relève</Link></p>
  <ErrorBox message={error} retry={load} />
{:else}
  <p class="crumb"><Link href="/">La relève</Link> / {data.name}</p>
  <div class="title">
    <h1>{data.name} {data.version}</h1>
    <Pill status={data.status} />
  </div>

  {#if data.busy}
    <p class="lede" role="status">Sauvegarde en cours, la mise à jour suit. La page se rafraîchit toute seule.</p>
  {:else if can('backup') || can('apply') || can('hold') || can('release') || can('rollback')}
    <div class="btns actions">
      {#if data.status === 'pending'}
        {#if can('backup')}
          <button class="btn primary" type="button" disabled={acting !== null} onclick={() => run('backup')}>
            {#if acting === 'backup'}Sauvegarde…{:else}Sauvegarder puis appliquer{/if}
          </button>
        {:else if can('apply')}
          <button class="btn primary" type="button" disabled={acting !== null} onclick={() => run('apply')}>
            {#if acting === 'apply'}Application…{:else}Appliquer cette version{/if}
          </button>
        {/if}
        {#if can('hold')}
          <button class="btn" type="button" disabled={acting !== null} onclick={() => run('hold')}>
            {#if acting === 'hold'}En attente…{:else}Garder en attente{/if}
          </button>
        {/if}
      {/if}
      {#if data.status === 'held' && can('release')}
        <button class="btn" type="button" disabled={acting !== null} onclick={() => run('release')}>
          {#if acting === 'release'}Reproposition…{:else}Reproposer{/if}
        </button>
      {/if}
      {#if can('rollback')}
        <button class="btn" type="button" disabled={acting !== null} onclick={() => run('rollback')}>
          {#if acting === 'rollback'}Retour…{:else}Revenir à la version précédente{/if}
        </button>
      {/if}
    </div>
  {/if}

  {#if data.reason}
    <p class="lede">{data.reason}</p>
  {/if}
  {#if data.last_error && !data.busy}
    <p class="alert" role="alert">La dernière tentative n’a pas abouti : {data.last_error}.</p>
  {/if}
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <div class="stack">
    <div class="cols">
      <div class="column">
        <section class="card">
          <header>
            <h2>Ce qui change</h2>
            {#if data.notes_kind === 'releases'}<span>Toutes les versions traversées</span>{/if}
            {#if data.summary && data.notes_kind !== 'rebuild'}<span>Résumé écrit par l’IA</span>{/if}
          </header>
          {#if data.summary}
            <p>{data.summary}</p>
            {#if data.risk}<p class="note">Risque estimé : {word(data.risk)}</p>{/if}
          {:else if data.notes_kind === 'none'}
            <div class="empty">
              <b>Image changée, aucune note trouvée</b>
              Déclare la source des notes pour ce service.
            </div>
          {:else if data.brain_error}
            <div class="empty">
              <b>Résumé indisponible</b>
              {data.brain_error}
            </div>
          {:else if data.no_summarizer && data.has_notes_url}
            <p>Aucun résumeur configuré.</p>
          {:else}
            <p class="note">Recherche des notes en cours.</p>
          {/if}
          {#if data.notes_url}
            <p class="more">
              <a href={data.notes_url} target="_blank" rel="noopener noreferrer">
                {#if data.notes_kind === 'commits'}Voir les commits{:else}Lire les notes de version{/if}
              </a>
            </p>
          {/if}
        </section>

        {#if data.breaking.length > 0}
          <section class="card">
            <header><h2>Ce qui peut casser</h2><span>Citations exactes des notes</span></header>
            {#each data.breaking as quote}
              <blockquote>“{quote}”</blockquote>
            {/each}
          </section>
        {/if}
      </div>

      <section class="card">
        <header><h2>Les faits</h2></header>
        <dl class="kv">
          <div><dt>Image</dt><dd class="mono">{data.image_ref}</dd></div>
          <div><dt>Avant</dt><dd class="mono">{data.before}</dd></div>
          <div><dt>Après</dt><dd class="mono">{data.after}</dd></div>
          {#if data.applied_at}
            <div><dt>Appliquée</dt><dd>{when(data.applied_at)}</dd></div>
          {/if}
          <div><dt>Vue par Dozy</dt><dd>{when(data.detected_at)}</dd></div>
        </dl>
      </section>
    </div>

    {#if data.checkpoints}
      <section class="card">
        <header><h2>Points de contrôle</h2></header>
        <table>
          <thead>
            <tr><th>Moment</th><th>Résultat</th><th>Redémarrages</th><th>Santé</th></tr>
          </thead>
          <tbody>
            {#each data.checkpoints as checkpoint}
              <tr>
                <td>
                  <b>{checkpoint.label}</b>
                  <span class="sub">{when(checkpoint.at)}</span>
                </td>
                <td>
                  {#if checkpoint.result === 'passed'}
                    <span class="pill pos">Réussi</span>
                  {:else if checkpoint.result === 'nothing_wrong'}
                    <span class="pill">Rien d’anormal</span>
                  {:else if checkpoint.result === 'stopped'}
                    <span class="pill">Arrêté</span>
                  {:else if checkpoint.result === 'unmeasured'}
                    <span class="note">Non mesuré</span>
                  {:else if checkpoint.result === 'failed'}
                    <span class="pill neg">Échec</span>
                  {:else}
                    <span class="note">{data.status === 'watching' ? 'À venir' : 'Non mesuré'}</span>
                  {/if}
                </td>
                <td data-l="Redémarrages">{checkpoint.restarts ?? '—'}</td>
                <td data-l="Santé">
                  {#if checkpoint.health === ''}
                    aucun healthcheck
                  {:else if checkpoint.health}
                    {word(checkpoint.health)}
                  {:else}
                    —
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </section>
    {/if}

    {#if data.log_excerpt}
      <section class="card">
        <header><h2>La preuve</h2><span>Dernières lignes du journal, gardées sur cette machine</span></header>
        <pre>{data.log_excerpt}</pre>
      </section>
    {/if}
  </div>

  {#if dialog}
    <ConfirmDialog
      title={dialog.title}
      text={dialog.text}
      confirmLabel={dialog.confirmLabel}
      onconfirm={() => perform(dialog.action)}
      oncancel={() => (dialog = null)}
    />
  {/if}
{/if}
