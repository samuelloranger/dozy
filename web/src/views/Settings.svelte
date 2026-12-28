<script>
  import { onDestroy } from 'svelte';
  import { apiGet, apiPost, app, setSaved, setTitle } from '../lib/state.svelte.js';
  import * as pushClient from '../lib/push.js';
  import { when, word } from '../lib/format.js';
  import { localeTag, setLocale, t } from '../lib/i18n.svelte.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Loading from '../lib/Loading.svelte';

  const lanes = $derived([
    ['auto', t('settings.lane.auto')],
    ['ask', t('settings.lane.ask')],
    ['never', t('settings.lane.never')],
  ]);

  // Anchored sections: the nav below deep-links each card (/settings#brain)
  // and tracks which one is on screen.
  const sections = $derived([
    { id: 'updates', label: t('app.nav.updates') },
    { id: 'brain', label: t('settings.brain.title') },
    { id: 'notifications', label: t('settings.push.title') },
    { id: 'version', label: t('settings.selfUpdate.title') },
    { id: 'rest', label: t('settings.rest.title') },
  ]);
  let activeSection = $state('');
  let hashHandled = false;

  function goSection(event, id) {
    event.preventDefault();
    history.replaceState({}, '', `#${id}`);
    activeSection = id;
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
    document.getElementById(id)?.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth', block: 'start' });
  }

  $effect(() => {
    if (!data) return;
    if (!hashHandled) {
      hashHandled = true;
      const hash = location.hash.slice(1);
      if (sections.some((section) => section.id === hash)) {
        activeSection = hash;
        requestAnimationFrame(() => document.getElementById(hash)?.scrollIntoView({ block: 'start' }));
      }
    }
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) activeSection = entry.target.id;
        }
      },
      { rootMargin: '-15% 0px -75% 0px' },
    );
    for (const section of sections) {
      const el = document.getElementById(section.id);
      if (el) observer.observe(el);
    }
    return () => observer.disconnect();
  });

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
    language: 'en',
    self_update_check: 'no',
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
        pushNotice = t('settings.push.enabledNotice');
      } else if (result.permission === 'denied') {
        pushError = t('settings.push.deniedError');
      } else {
        pushError = t('settings.push.notGranted');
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
      pushNotice = t('settings.push.disabledNotice');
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
        pushError = t('settings.push.testFailed', { count: result.failed });
      } else if (Number(result.sent ?? 0) > 1) {
        pushNotice = t('settings.push.testSentMany', { count: result.sent });
      } else if (Number(result.sent ?? 0) === 1) {
        pushNotice = t('settings.push.testSentOne');
      } else if (removed > 0) {
        pushNotice = t('settings.push.expiredRemoved');
      } else {
        pushNotice = t('settings.push.noDeviceSubscribed');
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
        updates.language = json.updates.language ?? 'en';
        updates.self_update_check = json.updates.self_update_check ?? 'no';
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

  $effect(() => {
    setTitle(t('app.nav.settings'));
  });

  // The language select previews live via setLocale; only a successful save
  // makes that preview the server's language.
  let languageSaved = false;

  onDestroy(() => {
    // Leaving without saving the previewed language (including via another
    // form's SavedView, which also sets app.saved) restores the server's.
    if (!languageSaved && app.shell.language) setLocale(app.shell.language);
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
        language: updates.language,
        self_update_check: updates.self_update_check,
      });
      languageSaved = true;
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

  let checkingSelf = $state(false);
  let updatingSelf = $state(false);
  let selfError = $state('');

  async function checkSelf() {
    if (checkingSelf) return;
    checkingSelf = true;
    selfError = '';
    try {
      await apiPost('/api/settings/self-update/check');
      await load();
    } catch (e) {
      selfError = e instanceof Error ? e.message : String(e);
    } finally {
      checkingSelf = false;
    }
  }

  async function updateSelf() {
    if (updatingSelf) return;
    updatingSelf = true;
    selfError = '';
    try {
      const result = await apiPost('/api/settings/self-update/apply');
      setSaved(result?.note ?? '', '/settings');
    } catch (e) {
      selfError = e instanceof Error ? e.message : String(e);
    } finally {
      updatingSelf = false;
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
  <h1>{t('app.nav.settings')}</h1>
  <p class="lede">{t('settings.lede')}</p>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <nav class="settings-nav" aria-label={t('settings.nav.aria')}>
    {#each sections as section (section.id)}
      <a
        href={`#${section.id}`}
        aria-current={activeSection === section.id ? 'true' : undefined}
        onclick={(event) => goSection(event, section.id)}
      >
        {section.label}
      </a>
    {/each}
  </nav>

  <div class="stack">
    <section class="card" id="updates">
      <header>
        <h2>{t('app.nav.updates')}</h2>
        <span>overrides.toml</span>
      </header>
      <form onsubmit={saveUpdates}>
        <div class="f">
          <label for="update_at">{t('settings.updates.updateAt')}</label>
          <input id="update_at" name="update_at" bind:value={updates.update_at} spellcheck="false" autocomplete="off" />
          <span class="note">{t('settings.updates.updateAtNote')}</span>
        </div>
        <div class="f">
          <label for="default_lane">{t('settings.updates.defaultLane')}</label>
          <select id="default_lane" name="default_lane" bind:value={updates.default_lane}>
            {#each lanes as [value, text] (value)}
              <option {value}>{text}</option>
            {/each}
          </select>
        </div>
        <div class="f">
          <label for="min_age">{t('settings.updates.minAge')}</label>
          <input id="min_age" name="min_age" bind:value={updates.min_age} spellcheck="false" autocomplete="off" />
          <span class="note">{t('settings.updates.minAgeNote')}</span>
        </div>
        <div class="f">
          <label for="auto_rollback">{t('settings.updates.autoRollback')}</label>
          <select id="auto_rollback" name="auto_rollback" bind:value={updates.auto_rollback}>
            <option value="yes">{t('settings.updates.autoRollbackYes')}</option>
            <option value="no">{t('settings.updates.autoRollbackNo')}</option>
          </select>
        </div>
        <div class="f">
          <label for="digest_at">{t('settings.updates.digestAt')}</label>
          <input id="digest_at" name="digest_at" bind:value={updates.digest_at} spellcheck="false" autocomplete="off" />
          <span class="note">HH:MM.</span>
        </div>
        <div class="f">
          <label for="language">{t('settings.language')}</label>
          <select
            id="language"
            name="language"
            bind:value={updates.language}
            onchange={(event) => setLocale(event.currentTarget.value)}
          >
            <option value="en">{t('settings.language.en')}</option>
            <option value="fr">{t('settings.language.fr')}</option>
          </select>
          <span class="note">{t('settings.language.note')}</span>
        </div>
        <div class="f">
          <label for="self_update_check">{t('settings.selfUpdate.check')}</label>
          <select id="self_update_check" name="self_update_check" bind:value={updates.self_update_check}>
            <option value="yes">{t('settings.selfUpdate.checkYes')}</option>
            <option value="no">{t('settings.selfUpdate.checkNo')}</option>
          </select>
          <span class="note">{t('settings.selfUpdate.checkNote')}</span>
        </div>
        {#if updatesError}
          <p class="alert" role="alert">{updatesError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingUpdates}>
          {#if savingUpdates}{t('settings.saving')}{:else}{t('settings.save')}{/if}
        </button>
      </form>
    </section>

    <section class="card" id="brain">
      <header>
        <h2>{t('settings.brain.title')}</h2>
        <span>brain.toml</span>
      </header>
      <form onsubmit={saveBrain}>
        <div class="f">
          <label for="backend">{t('settings.brain.provider')}</label>
          <select id="backend" name="backend" bind:value={brain.backend}>
            <option value="opencode">{t('settings.brain.backendOpencode')}</option>
            <option value="openai">{t('settings.brain.backendOpenai')}</option>
            <option value="none">{t('common.none')}</option>
          </select>
        </div>
        <div class="f">
          <label for="base_url">{t('settings.brain.baseUrl')}</label>
          <input id="base_url" name="base_url" bind:value={brain.base_url} spellcheck="false" autocomplete="off" />
          <span class="note">{t('settings.brain.baseUrlNote')}</span>
        </div>
        <div class="f">
          <label for="model">{t('settings.brain.model')}</label>
          <input id="model" name="model" bind:value={brain.model} spellcheck="false" autocomplete="off" />
        </div>
        <div class="f">
          <label for="key">{t('settings.brain.apiKey')}</label>
          <input
            id="key"
            name="key"
            type="password"
            bind:value={brain.key}
            autocomplete="off"
            placeholder={t('settings.brain.apiKeyPlaceholder')}
          />
          <span class="note">{t('settings.brain.apiKeyNote')}</span>
        </div>
        {#if brainError}
          <p class="alert" role="alert">{brainError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingBrain}>
          {#if savingBrain}{t('settings.saving')}{:else}{t('settings.save')}{/if}
        </button>
      </form>
      {#if data.brain.backend !== 'none'}
        <form class="more" onsubmit={(event) => { event.preventDefault(); testBrain(); }}>
          <button class="btn" type="submit" disabled={testing}>
            {#if testing}{t('settings.brain.testing')}{:else}{t('settings.brain.test')}{/if}
          </button>
        </form>
        {#if testError}
          <p class="alert" role="alert">{testError}</p>
        {/if}
      {/if}
    </section>

    <section class="card" id="notifications">
      <header>
        <h2>{t('settings.push.title')}</h2>
        <span>Web Push</span>
      </header>
      <p class="lede">{t('settings.push.lede')}</p>
      {#if pushState.install}
        <div class="callout">
          <b>{t('settings.push.installTitle')}</b>
          <p>
            {@html t('settings.push.installBody', {
              share: `<strong>${t('settings.push.share')}</strong>`,
              addToHome: `<strong>${t('settings.push.addToHome')}</strong>`,
            })}
          </p>
        </div>
      {:else if !pushState.supported}
        <p class="note more">{t('settings.push.unsupported')}</p>
      {:else}
        <dl class="kv more">
          <div>
            <dt>{t('settings.push.thisDevice')}</dt>
            <dd>
              {#if pushState.permission === 'granted' && pushState.subscribed}
                {t('settings.push.enabled')}
              {:else if pushState.permission === 'denied'}
                {t('settings.push.denied')}
              {:else}
                {t('settings.push.notYetEnabled')}
              {/if}
            </dd>
          </div>
          <div>
            <dt>{t('settings.push.subscribedDevices')}</dt>
            <dd>
              {#if pushState.subscriptions === 0}
                {t('common.none')}
              {:else}
                {pushState.subscriptions}
              {/if}
            </dd>
          </div>
        </dl>
        {#if pushState.permission === 'denied'}
          <p class="note more">{t('settings.push.deniedHint')}</p>
        {/if}
        <div class="btns more">
          {#if pushState.subscribed}
            <button class="btn" type="button" onclick={disablePush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'disable'}{t('settings.push.disabling')}{:else}{t('settings.push.disable')}{/if}
            </button>
          {:else if pushState.permission !== 'denied'}
            <button class="btn primary" type="button" onclick={enablePush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'enable'}{t('settings.push.enabling')}{:else}{t('settings.push.enable')}{/if}
            </button>
          {/if}
          {#if pushState.subscriptions > 0}
            <button class="btn" type="button" onclick={testPush} disabled={pushBusy !== ''}>
              {#if pushBusy === 'test'}{t('settings.push.sending')}{:else}{t('settings.push.sendTest')}{/if}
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
            <h2>{t('format.pill.failed')}</h2>
          {:else}
            <h2>{t('settings.test.responseIn', { seconds: Number(testResult.seconds ?? 0).toLocaleString(localeTag(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }) })}</h2>
            <span>{t('settings.test.risk', { risk: word(testResult.risk) })}</span>
          {/if}
        </header>
        <p class="note">{t('settings.test.trapNote')}</p>
        {#if testResult.failure}
          <p class="alert" role="alert">{testResult.failure}</p>
        {:else}
          <p>{testResult.summary}</p>
          {#each testResult.breaking ?? [] as quote}
            <blockquote>“{quote}”</blockquote>
          {/each}
          <p class="note more">
            {#if testResult.risk === 'high'}
              {t('settings.test.trapFailed')}
            {:else}
              {t('settings.test.missedBreaking')}
            {/if}
          </p>
        {/if}
        <p class="more">
          <button class="btn text" type="button" onclick={() => (testResult = null)}>{t('common.close')}</button>
        </p>
      </section>
    {/if}

    <section class="card" id="version">
      <header>
        <h2>{t('settings.selfUpdate.title')}</h2>
        <span>{data.self_update?.current ?? ''}</span>
      </header>
      <dl class="kv">
        <div><dt>{t('settings.selfUpdate.current')}</dt><dd>{data.self_update?.current ?? ''}</dd></div>
        <div>
          <dt>{t('settings.selfUpdate.available')}</dt>
          <dd>
            {#if data.self_update?.available}
              {data.self_update.available}
              <a href={`https://github.com/samuelloranger/dozy/releases/tag/${data.self_update.available}`} target="_blank" rel="noreferrer">
                {t('app.selfUpdate.notes')}
              </a>
            {:else}
              {t('settings.selfUpdate.upToDate')}
            {/if}
          </dd>
        </div>
        <div>
          <dt>{t('settings.selfUpdate.lastCheck')}</dt>
          <dd>{data.self_update?.checked_at ? when(data.self_update.checked_at) : t('settings.selfUpdate.never')}</dd>
        </div>
      </dl>
      <div class="btns more">
        <button class="btn" type="button" onclick={checkSelf} disabled={checkingSelf}>
          {#if checkingSelf}{t('settings.selfUpdate.checking')}{:else}{t('settings.selfUpdate.checkNow')}{/if}
        </button>
        {#if data.self_update?.available}
          <button class="btn primary" type="button" onclick={updateSelf} disabled={updatingSelf}>
            {#if updatingSelf}{t('settings.selfUpdate.updating')}{:else}{t('settings.selfUpdate.update', { latest: data.self_update.available })}{/if}
          </button>
        {/if}
      </div>
      {#if selfError}
        <p class="alert" role="alert">{selfError}</p>
      {/if}
    </section>

    <section class="card" id="rest">
      <header>
        <h2>{t('settings.rest.title')}</h2>
        <span>dozy.toml</span>
      </header>
      <dl class="kv">
        <div><dt>{t('settings.rest.checkpoints')}</dt><dd>{data.checkpoints}</dd></div>
        <div><dt>{t('settings.rest.ntfyTopic')}</dt><dd>{data.ntfy_topic ?? t('format.word.none')}</dd></div>
        <div><dt>{t('settings.rest.backupMaxAge')}</dt><dd>{data.backup_max_age}</dd></div>
        <div>
          <dt>{t('settings.rest.lastOnDemandCheck')}</dt>
          <dd>{data.checked_at ? when(data.checked_at) : t('settings.rest.never')}</dd>
        </div>
      </dl>
    </section>
  </div>
{/if}
