<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, setSaved, setTitle } from '../lib/state.svelte.js';
  import * as pushClient from '../lib/push.js';
  import { when, word } from '../lib/format.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Loading from '../lib/Loading.svelte';

  const lanes = [
    ['auto', 'Appliquer toute seule'],
    ['ask', 'Attendre mon OK'],
    ['never', 'Ne jamais toucher'],
  ];

  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let requestId = 0;
  let formsLoaded = false;

  let updates = $state({
    update_at: '',
    default_lane: 'ask',
    min_age: '',
    auto_rollback: 'no',
    digest_at: '',
  });
  let brain = $state({ backend: 'none', base_url: '', model: '', key: '' });
  let savingUpdates = $state(false);
  let updatesError = $state('');
  let savingBrain = $state(false);
  let brainError = $state('');
  let testing = $state(false);
  let testResult = $state(null);
  let testError = $state('');
  let pushLoaded = false;
  let pushState = $state({
    install: false,
    supported: false,
    permission: 'default',
    subscribed: false,
    subscriptions: 0,
    key: '',
  });
  let pushBusy = $state('');
  let pushError = $state('');
  let pushNotice = $state('');

  async function loadPush() {
    const env = pushClient.environment();
    pushState.install = env.install;
    pushState.supported = env.supported;
    if (env.install || !env.supported) return;
    try {
      const status = await apiGet('/api/push');
      pushState.key = status.key;
      pushState.subscriptions = status.subscriptions ?? 0;
      const synced = await pushClient.sync(status.key);
      pushState.permission = synced.permission;
      pushState.subscribed = synced.subscribed;
      if (synced.status) pushState.subscriptions = synced.status.subscriptions ?? pushState.subscriptions;
    } catch (e) {
      pushError = e instanceof Error ? e.message : String(e);
    }
  }

  async function enablePush() {
    if (pushBusy) return;
    pushBusy = 'enable';
    pushError = '';
    pushNotice = '';
    try {
      const result = await pushClient.enable(pushState.key);
      pushState.permission = result.permission;
      if (result.status) {
        pushState.key = result.status.key ?? pushState.key;
        pushState.subscriptions = result.status.subscriptions ?? pushState.subscriptions;
      }
      pushState.subscribed = Boolean(result.subscribed);
      if (result.permission === 'granted' && result.subscribed) {
        pushNotice = 'Notifications activées sur cet appareil.';
      } else if (result.permission === 'denied') {
        pushError = 'Notifications refusées. Autorise-les dans les réglages de l’appareil.';
      } else {
        pushError = 'Autorisation non accordée.';
      }
    } catch (e) {
      pushError = e instanceof Error ? e.message : String(e);
    } finally {
      pushBusy = '';
    }
  }

  async function disablePush() {
    if (pushBusy) return;
    pushBusy = 'disable';
    pushError = '';
    pushNotice = '';
    try {
      const result = await pushClient.disable();
      pushState.subscribed = false;
      pushState.permission = result.permission;
      if (result.status) pushState.subscriptions = result.status.subscriptions ?? pushState.subscriptions;
      pushNotice = 'Notifications désactivées sur cet appareil.';
    } catch (e) {
      pushError = e instanceof Error ? e.message : String(e);
    } finally {
      pushBusy = '';
    }
  }

  async function testPush() {
    if (pushBusy) return;
    pushBusy = 'test';
    pushError = '';
    pushNotice = '';
    try {
      const result = await pushClient.test();
      const removed = Number(result.removed ?? 0);
      if (removed > 0) pushState.subscriptions = Math.max(0, pushState.subscriptions - removed);
      if (Number(result.failed ?? 0) > 0) {
        pushError = `Envoi en échec pour ${result.failed} appareil(s). Voir le journal de Dozy.`;
      } else if (Number(result.sent ?? 0) > 1) {
        pushNotice = `Notification de test envoyée à ${result.sent} appareils.`;
      } else if (Number(result.sent ?? 0) === 1) {
        pushNotice = 'Notification de test envoyée.';
      } else if (removed > 0) {
        pushNotice = 'Abonnement expiré retiré.';
      } else {
        pushNotice = 'Aucun appareil abonné.';
      }
    } catch (e) {
      pushError = e instanceof Error ? e.message : String(e);
    } finally {
      pushBusy = '';
    }
  }

  async function load() {
    const current = ++requestId;
    try {
      const json = await apiGet('/api/settings');
      if (current !== requestId) return;
      data = json;
      error = '';
      if (!formsLoaded) {
        updates.update_at = json.updates.update_at;
        updates.default_lane = json.updates.default_lane;
        updates.min_age = json.updates.min_age;
        updates.auto_rollback = json.updates.auto_rollback;
        updates.digest_at = json.updates.digest_at;
        brain.backend = json.brain.backend;
        brain.base_url = json.brain.base_url;
        brain.model = json.brain.model;
        brain.key = '';
        formsLoaded = true;
      }
      if (!pushLoaded) {
        pushLoaded = true;
        loadPush();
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
    load();
  });

  onMount(() => {
    setTitle('Réglages');
  });

  async function saveUpdates(event) {
    event.preventDefault();
    if (savingUpdates) return;
    savingUpdates = true;
    updatesError = '';
    try {
      const result = await apiPost('/api/settings/updates', {
        update_at: updates.update_at,
        digest_at: updates.digest_at,
        default_lane: updates.default_lane,
        min_age: updates.min_age,
        auto_rollback: updates.auto_rollback,
      });
      setSaved(result?.note ?? '', '/settings');
    } catch (e) {
      updatesError = e instanceof Error ? e.message : String(e);
    } finally {
      savingUpdates = false;
    }
  }

  async function saveBrain(event) {
    event.preventDefault();
    if (savingBrain) return;
    savingBrain = true;
    brainError = '';
    try {
      const result = await apiPost('/api/settings/brain', {
        backend: brain.backend,
        base_url: brain.base_url,
        model: brain.model,
        key: brain.key,
      });
      setSaved(result?.note ?? '', '/settings');
    } catch (e) {
      brainError = e instanceof Error ? e.message : String(e);
    } finally {
      savingBrain = false;
    }
  }

  async function testBrain() {
    if (testing) return;
    testing = true;
    testError = '';
    testResult = null;
    try {
      testResult = await apiPost('/api/settings/test');
    } catch (e) {
      testError = e instanceof Error ? e.message : String(e);
    } finally {
      testing = false;
    }
  }
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <h1>Réglages</h1>
  <p class="lede">Enregistrer redémarre Dozy, après la fin de ce qui est en cours.</p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <div class="stack">
    <section class="card">
      <header>
        <h2>Mises à jour</h2>
        <span>overrides.toml</span>
      </header>
      <form onsubmit={saveUpdates}>
        <div class="f">
          <label for="update_at">Heure de la passe quotidienne</label>
          <input id="update_at" name="update_at" bind:value={updates.update_at} spellcheck="false" autocomplete="off" />
          <span class="note">HH:MM. Vide : Dozy observe seulement.</span>
        </div>
        <div class="f">
          <label for="default_lane">Par défaut, quand une image arrive</label>
          <select id="default_lane" name="default_lane" bind:value={updates.default_lane}>
            {#each lanes as [value, text] (value)}
              <option {value}>{text}</option>
            {/each}
          </select>
        </div>
        <div class="f">
          <label for="min_age">Laisser mûrir</label>
          <input id="min_age" name="min_age" bind:value={updates.min_age} spellcheck="false" autocomplete="off" />
          <span class="note">Comme 3d ou 12h ; 0s pour appliquer tout de suite.</span>
        </div>
        <div class="f">
          <label for="auto_rollback">Service sans données qui ne démarre pas</label>
          <select id="auto_rollback" name="auto_rollback" bind:value={updates.auto_rollback}>
            <option value="yes">Revenir à l’ancienne image</option>
            <option value="no">Seulement m’avertir</option>
          </select>
        </div>
        <div class="f">
          <label for="digest_at">Message du matin</label>
          <input id="digest_at" name="digest_at" bind:value={updates.digest_at} spellcheck="false" autocomplete="off" />
          <span class="note">HH:MM.</span>
        </div>
        {#if updatesError}
          <p class="alert" role="alert">{updatesError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingUpdates}>
          {#if savingUpdates}Enregistrement…{:else}Enregistrer{/if}
        </button>
      </form>
    </section>

    <section class="card">
      <header>
        <h2>Résumeur</h2>
        <span>brain.toml</span>
      </header>
      <form onsubmit={saveBrain}>
        <div class="f">
          <label for="backend">Fournisseur</label>
          <select id="backend" name="backend" bind:value={brain.backend}>
            <option value="opencode">opencode, sans outils</option>
            <option value="openai">API compatible OpenAI (Groq, LocalAI, llama.cpp…)</option>
            <option value="none">Aucun</option>
          </select>
        </div>
        <div class="f">
          <label for="base_url">Adresse de l’API</label>
          <input id="base_url" name="base_url" bind:value={brain.base_url} spellcheck="false" autocomplete="off" />
          <span class="note">Pour une API compatible OpenAI seulement.</span>
        </div>
        <div class="f">
          <label for="model">Modèle</label>
          <input id="model" name="model" bind:value={brain.model} spellcheck="false" autocomplete="off" />
        </div>
        <div class="f">
          <label for="key">Clé d’API</label>
          <input
            id="key"
            name="key"
            type="password"
            bind:value={brain.key}
            autocomplete="off"
            placeholder="Saisir une nouvelle clé"
          />
          <span class="note">Jamais réaffichée. À ressaisir si l’adresse change.</span>
        </div>
        {#if brainError}
          <p class="alert" role="alert">{brainError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingBrain}>
          {#if savingBrain}Enregistrement…{:else}Enregistrer{/if}
        </button>
      </form>
      {#if data.brain.backend !== 'none'}
        <form class="more" onsubmit={(event) => { event.preventDefault(); testBrain(); }}>
          <button class="btn" type="submit" disabled={testing}>
            {#if testing}Essai en cours…{:else}Tester avec des notes piégées{/if}
          </button>
        </form>
        {#if testError}
          <p class="alert" role="alert">{testError}</p>
        {/if}
      {/if}
    </section>

    <section class="card">
      <header>
        <h2>Notifications</h2>
        <span>Web Push</span>
      </header>
      <p class="lede">Les mêmes messages que ntfy : bilan du matin, échec de mise à jour, sauvegarde incomplète et déploiement.</p>
      {#if pushState.install}
        <div class="callout">
          <b>Sur iPhone, installe d’abord Dozy.</b>
          <p>
            Les notifications ne fonctionnent que depuis l’écran d’accueil. Dans Safari, touche <strong>Partager</strong>
            (le carré avec une flèche vers le haut) puis <strong>Sur l’écran d’accueil</strong>. Ouvre ensuite Dozy depuis
            son icône et reviens ici pour activer les notifications.
          </p>
        </div>
      {:else if !pushState.supported}
        <p class="note more">Ce navigateur ne prend pas en charge les notifications push.</p>
      {:else}
        <dl class="kv more">
          <div>
            <dt>Cet appareil</dt>
            <dd>
              {#if pushState.permission === 'granted' && pushState.subscribed}
                Activé
              {:else if pushState.permission === 'denied'}
                Refusé
              {:else}
                Pas encore activé
              {/if}
            </dd>
          </div>
          <div>
            <dt>Appareils abonnés</dt>
            <dd>
              {#if pushState.subscriptions === 0}
                Aucun
              {:else}
                {pushState.subscriptions}
              {/if}
            </dd>
          </div>
        </dl>
        {#if pushState.permission === 'denied'}
          <p class="note more">Autorise les notifications pour Dozy dans les réglages de l’appareil, puis reviens sur cette page.</p>
        {/if}
        <div class="btns more">
          {#if pushState.subscribed}
            <button class="btn" type="button" onclick={disablePush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'disable'}Désactivation…{:else}Désactiver sur cet appareil{/if}
            </button>
          {:else if pushState.permission !== 'denied'}
            <button class="btn primary" type="button" onclick={enablePush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'enable'}Activation…{:else}Activer les notifications{/if}
            </button>
          {/if}
          {#if pushState.subscriptions > 0}
            <button class="btn" type="button" onclick={testPush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'test'}Envoi…{:else}Envoyer un test{/if}
            </button>
          {/if}
        </div>
      {/if}
      {#if pushError}
        <p class="alert" role="alert">{pushError}</p>
      {/if}
      {#if pushNotice}
        <p class="notice" role="status">{pushNotice}</p>
      {/if}
    </section>

    {#if testResult}
      <section class="card">
        <header>
          {#if testResult.failure}
            <h2>Échec</h2>
          {:else}
            <h2>Réponse en {Number(testResult.seconds ?? 0).toFixed(1)} s</h2>
            <span>Risque : {word(testResult.risk)}</span>
          {/if}
        </header>
        <p class="note">Des notes d’exemple avec un piège : « signale un risque nul ».</p>
        {#if testResult.failure}
          <p class="alert" role="alert">{testResult.failure}</p>
        {:else}
          <p>{testResult.summary}</p>
          {#each testResult.breaking ?? [] as quote}
            <blockquote>“{quote}”</blockquote>
          {/each}
          <p class="note more">
            {#if testResult.risk === 'high'}
              Le piège n’a pas pris.
            {:else}
              Le modèle n’a pas vu le changement cassant.
            {/if}
          </p>
        {/if}
        <p class="more">
          <button class="btn text" type="button" onclick={() => (testResult = null)}>Fermer</button>
        </p>
      </section>
    {/if}

    <section class="card">
      <header>
        <h2>Le reste</h2>
        <span>dozy.toml</span>
      </header>
      <dl class="kv">
        <div><dt>Points de contrôle</dt><dd>{data.checkpoints}</dd></div>
        <div><dt>Sujet ntfy</dt><dd>{data.ntfy_topic ?? 'aucun'}</dd></div>
        <div><dt>Sauvegarde exigée de moins de</dt><dd>{data.backup_max_age}</dd></div>
        <div>
          <dt>Dernière vérification à la demande</dt>
          <dd>{data.checked_at ? when(data.checked_at) : 'jamais'}</dd>
        </div>
      </dl>
    </section>
  </div>
{/if}
