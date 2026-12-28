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

  // Settings is split into short tabs. Deep links keep working: the hash
  // names the tab, and the pre-tab anchors from the comfort wave map onto
  // the tab that now holds that content (/settings#rest -> General).
  const tabs = $derived([
    { id: 'updates', label: t('app.nav.updates') },
    { id: 'brain', label: t('settings.brain.title') },
    { id: 'notifications', label: t('settings.push.title') },
    { id: 'webhooks', label: t('settings.general.webhooks') },
    { id: 'general', label: t('settings.tabs.general') },
    { id: 'version', label: t('settings.selfUpdate.title') },
    { id: 'advanced', label: t('settings.tabs.advanced') },
  ]);
  const legacyHash = { rest: 'general' };
  let activeTab = $state('updates');

  function tabFromHash() {
    const hash = location.hash.slice(1);
    const id = legacyHash[hash] ?? hash;
    return tabs.some((tab) => tab.id === id) ? id : null;
  }

  function selectTab(id, focus = false) {
    activeTab = id;
    history.replaceState({}, '', `#${id}`);
    if (focus) document.getElementById(`tab-${id}`)?.focus();
  }

  function onTabKeydown(event) {
    const ids = tabs.map((tab) => tab.id);
    const index = ids.indexOf(activeTab);
    let next = null;
    if (event.key === 'ArrowRight') next = ids[(index + 1) % ids.length];
    else if (event.key === 'ArrowLeft') next = ids[(index - 1 + ids.length) % ids.length];
    else if (event.key === 'Home') next = ids[0];
    else if (event.key === 'End') next = ids[ids.length - 1];
    if (next) {
      event.preventDefault();
      selectTab(next, true);
    }
  }

  $effect(() => {
    const fromHash = tabFromHash();
    if (fromHash) activeTab = fromHash;
    const onHashChange = () => {
      const id = tabFromHash();
      if (id) activeTab = id;
    };
    addEventListener('hashchange', onHashChange);
    return () => removeEventListener('hashchange', onHashChange);
  });

  // Environment overrides (DOZY_*) win over the database: badge + disable.
  const managed = (field) => Boolean(data?.managed_env?.includes(field));
  const brainManaged = (field) => Boolean(data?.brain_managed_env?.includes(field));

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
  let brain = $state({ backend: 'none', base_url: '', model: '', key: '', timeout: '', max_input_chars: '' });
  let general = $state({
    stacks_dir: '', public_url: '', interval: '', checkpoints: '', heartbeat_url: '',
    backup_dir: '', backup_max_age: '', ntfy_url: '', ntfy_topic: '', ntfy_token: '', github_token: '',
    webhook_name: '', webhook_project: '', webhook_services: '', webhook_token: '', webhook_remove: 'no',
  });
  let savingGeneral = $state(false);
  let generalError = $state('');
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
        brain.timeout = json.brain.timeout ?? '';
        brain.max_input_chars = json.brain.max_input_chars ?? '';
        Object.assign(general, json.general ?? {});
        general.ntfy_token = '';
        general.github_token = '';
        general.webhook_name = '';
        general.webhook_project = '';
        general.webhook_services = '';
        general.webhook_token = '';
        general.webhook_remove = 'no';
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
      setSaved(result?.note ?? '', `/settings#${activeTab}`);
    } catch (e) {
      updatesError = e instanceof Error ? e.message : String(e);
    } finally {
      savingUpdates = false;
    }
  }

  // Three forms share one endpoint; each sends only what it shows.
  const generalForms = {
    general: ['stacks_dir', 'public_url', 'interval', 'checkpoints', 'heartbeat_url', 'backup_dir', 'backup_max_age', 'github_token'],
    ntfy: ['ntfy_url', 'ntfy_topic', 'ntfy_token'],
    webhooks: ['webhook_name', 'webhook_project', 'webhook_services', 'webhook_token', 'webhook_remove'],
  };

  async function saveGeneral(event, form) {
    event.preventDefault();
    if (savingGeneral) return;
    savingGeneral = true;
    generalError = '';
    try {
      const fields = Object.fromEntries(generalForms[form].map((key) => [key, general[key]]));
      const result = await apiPost('/api/settings/general', fields);
      setSaved(result?.note ?? '', `/settings#${activeTab}`);
    } catch (e) {
      generalError = e instanceof Error ? e.message : String(e);
    } finally {
      savingGeneral = false;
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
        timeout: brain.timeout,
        max_input_chars: brain.max_input_chars,
      });
      setSaved(result?.note ?? '', `/settings#${activeTab}`);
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
      setSaved(result?.note ?? '', `/settings#${activeTab}`);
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

  <div class="settings-tabs" role="tablist" aria-label={t('settings.nav.aria')} onkeydown={onTabKeydown}>
    {#each tabs as tab (tab.id)}
      <button
        type="button"
        role="tab"
        id={`tab-${tab.id}`}
        aria-selected={activeTab === tab.id}
        aria-controls={`panel-${tab.id}`}
        tabindex={activeTab === tab.id ? 0 : -1}
        onclick={() => selectTab(tab.id)}
      >
        {tab.label}
      </button>
    {/each}
  </div>

  <div class="stack">
    {#if activeTab === 'updates'}
    <section class="card" role="tabpanel" id="panel-updates" aria-labelledby="tab-updates">
      <header>
        <h2>{t('app.nav.updates')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <form onsubmit={saveUpdates}>
        <div class="f">
          <label for="update_at">{t('settings.updates.updateAt')}</label>
          {#if managed('update_at')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="update_at" name="update_at" bind:value={updates.update_at} spellcheck="false" autocomplete="off"  disabled={managed('update_at')}/>
          <span class="note">{t('settings.updates.updateAtNote')}</span>
        </div>
        <div class="f">
          <label for="default_lane">{t('settings.updates.defaultLane')}</label>
          {#if managed('default_lane')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <select id="default_lane" name="default_lane" bind:value={updates.default_lane} disabled={managed('default_lane')}>
            {#each lanes as [value, text] (value)}
              <option {value}>{text}</option>
            {/each}
          </select>
        </div>
        <div class="f">
          <label for="min_age">{t('settings.updates.minAge')}</label>
          {#if managed('min_age')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="min_age" name="min_age" bind:value={updates.min_age} spellcheck="false" autocomplete="off"  disabled={managed('min_age')}/>
          <span class="note">{t('settings.updates.minAgeNote')}</span>
        </div>
        <div class="f">
          <label for="auto_rollback">{t('settings.updates.autoRollback')}</label>
          {#if managed('auto_rollback')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <select id="auto_rollback" name="auto_rollback" bind:value={updates.auto_rollback} disabled={managed('auto_rollback')}>
            <option value="yes">{t('settings.updates.autoRollbackYes')}</option>
            <option value="no">{t('settings.updates.autoRollbackNo')}</option>
          </select>
        </div>
        <div class="f">
          <label for="digest_at">{t('settings.updates.digestAt')}</label>
          {#if managed('digest_at')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="digest_at" name="digest_at" bind:value={updates.digest_at} spellcheck="false" autocomplete="off"  disabled={managed('digest_at')}/>
          <span class="note">HH:MM.</span>
        </div>
        <div class="f">
          <label for="language">{t('settings.language')}</label>
          {#if managed('language')}<span class="pill warn">{t('settings.managed')}</span>{/if}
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
          {#if managed('self_update_check')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <select id="self_update_check" name="self_update_check" bind:value={updates.self_update_check} disabled={managed('self_update_check')}>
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
    {/if}

    {#if activeTab === 'brain'}
    <section class="card" role="tabpanel" id="panel-brain" aria-labelledby="tab-brain">
      <header>
        <h2>{t('settings.brain.title')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <form onsubmit={saveBrain}>
        <div class="f">
          <label for="backend">{t('settings.brain.provider')}</label>
          {#if brainManaged('backend')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <select id="backend" name="backend" bind:value={brain.backend} disabled={brainManaged('backend')}>
            <option value="opencode">{t('settings.brain.backendOpencode')}</option>
            <option value="openai">{t('settings.brain.backendOpenai')}</option>
            <option value="none">{t('common.none')}</option>
          </select>
        </div>
        <div class="f">
          <label for="base_url">{t('settings.brain.baseUrl')}</label>
          {#if brainManaged('base_url')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="base_url" name="base_url" bind:value={brain.base_url} spellcheck="false" autocomplete="off"  disabled={brainManaged('base_url')}/>
          <span class="note">{t('settings.brain.baseUrlNote')}</span>
        </div>
        <div class="f">
          <label for="model">{t('settings.brain.model')}</label>
          {#if brainManaged('model')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="model" name="model" bind:value={brain.model} spellcheck="false" autocomplete="off"  disabled={brainManaged('model')}/>
        </div>
        <div class="f">
          <label for="key">{t('settings.brain.apiKey')}</label>
          {#if brainManaged('api_key')}<span class="pill warn">{t('settings.managed')}</span>{/if}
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
        <div class="f">
          <label for="brain_timeout">{t('settings.brain.timeout')}</label>
          {#if brainManaged('timeout')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="brain_timeout" bind:value={brain.timeout} spellcheck="false" autocomplete="off"  disabled={brainManaged('timeout')}/>
        </div>
        <div class="f">
          <label for="brain_max_input">{t('settings.brain.maxInput')}</label>
          {#if brainManaged('max_input_chars')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="brain_max_input" bind:value={brain.max_input_chars} inputmode="numeric" autocomplete="off"  disabled={brainManaged('max_input_chars')}/>
        </div>
        {#if data.brain.key_managed}
          <p><span class="pill warn">{t('settings.managed')}</span></p>
        {:else}
          <p class="note">{data.brain.key_set ? t('settings.secretSet') : t('settings.secretUnset')}</p>
        {/if}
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
    {/if}

    {#if activeTab === 'notifications'}
    <section class="card" role="tabpanel" id="panel-notifications" aria-labelledby="tab-notifications">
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
    {/if}

    {#if activeTab === 'brain'}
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
    {/if}

    {#if activeTab === 'version'}
    <section class="card" role="tabpanel" id="panel-version" aria-labelledby="tab-version">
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
    {/if}

    {#if activeTab === 'notifications'}
    <section class="card" role="tabpanel" id="panel-notifications-ntfy" aria-labelledby="tab-notifications">
      <header>
        <h2>{t('settings.general.ntfy')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <form onsubmit={(event) => saveGeneral(event, 'ntfy')}>
        <div class="f">
          <label for="ntfy_url">{t('settings.general.ntfyUrl')}</label>
          {#if managed('ntfy_url')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="ntfy_url" bind:value={general.ntfy_url} spellcheck="false" autocomplete="off"  disabled={managed('ntfy_url')}/>
        </div>
        <div class="f">
          <label for="ntfy_topic">{t('settings.general.ntfyTopic')}</label>
          {#if managed('ntfy_topic')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="ntfy_topic" bind:value={general.ntfy_topic} spellcheck="false" autocomplete="off"  disabled={managed('ntfy_topic')}/>
        </div>
        <div class="f">
          <label for="ntfy_token">{t('settings.general.ntfyToken')}</label>
          <input id="ntfy_token" type="password" bind:value={general.ntfy_token} autocomplete="off" disabled={data.general?.ntfy_token?.managed} />
          {#if data.general?.ntfy_token?.managed}
            <span class="pill warn">{t('settings.managed')}</span>
          {:else}
            <span class="note">{data.general?.ntfy_token?.set ? t('settings.secretSet') : t('settings.secretUnset')}</span>
          {/if}
        </div>
        {#if generalError}
          <p class="alert" role="alert">{generalError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingGeneral}>
          {#if savingGeneral}{t('settings.saving')}{:else}{t('settings.save')}{/if}
        </button>
      </form>
    </section>
    {/if}
    {#if activeTab === 'webhooks'}
    <section class="card" role="tabpanel" id="panel-webhooks" aria-labelledby="tab-webhooks">
      <header>
        <h2>{t('settings.general.webhooks')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <form onsubmit={(event) => saveGeneral(event, 'webhooks')}>
        {#if data.general?.webhooks?.length}
          <dl class="kv">
            {#each data.general.webhooks as hook (hook.name)}
              <div><dt>{hook.name}</dt><dd>{hook.project} — {hook.services}</dd></div>
            {/each}
          </dl>
        {/if}
        <div class="f">
          <label for="webhook_name">{t('settings.general.webhookName')}</label>
          <input id="webhook_name" bind:value={general.webhook_name} spellcheck="false" autocomplete="off" />
          <span class="note">{t('settings.general.webhookServicesNote')}</span>
        </div>
        <div class="f">
          <label for="webhook_project">{t('settings.general.webhookProject')}</label>
          <input id="webhook_project" bind:value={general.webhook_project} spellcheck="false" autocomplete="off" />
        </div>
        <div class="f">
          <label for="webhook_services">{t('settings.general.webhookServices')}</label>
          <input id="webhook_services" bind:value={general.webhook_services} spellcheck="false" autocomplete="off" />
        </div>
        <div class="f">
          <label for="webhook_token">{t('settings.general.webhookToken')}</label>
          <input id="webhook_token" type="password" bind:value={general.webhook_token} autocomplete="off" />
          <span class="note">{t('settings.general.webhookTokenNote')}</span>
        </div>
        <div class="f">
          <label for="webhook_remove">{t('settings.general.webhookRemove')}</label>
          <select id="webhook_remove" bind:value={general.webhook_remove}>
            <option value="no">{t('settings.selfUpdate.checkNo')}</option>
            <option value="yes">{t('settings.selfUpdate.checkYes')}</option>
          </select>
        </div>
        {#if generalError}
          <p class="alert" role="alert">{generalError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingGeneral}>
          {#if savingGeneral}{t('settings.saving')}{:else}{t('settings.save')}{/if}
        </button>
      </form>
    </section>
    {/if}
    {#if activeTab === 'general'}
    <section class="card" role="tabpanel" id="panel-general" aria-labelledby="tab-general">
      <header>
        <h2>{t('settings.tabs.general')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <form onsubmit={(event) => saveGeneral(event, 'general')}>
        <div class="f">
          <label for="stacks_dir">{t('settings.general.stacksDir')}</label>
          {#if managed('stacks_dir')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="stacks_dir" bind:value={general.stacks_dir} spellcheck="false" autocomplete="off"  disabled={managed('stacks_dir')}/>
          <span class="note">{t('settings.general.stacksDirNote')}</span>
        </div>
        <div class="f">
          <label for="public_url">{t('settings.general.publicUrl')}</label>
          {#if managed('public_url')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="public_url" bind:value={general.public_url} spellcheck="false" autocomplete="off"  disabled={managed('public_url')}/>
          <span class="note">{t('settings.general.publicUrlNote')}</span>
        </div>
        <div class="f">
          <label for="interval">{t('settings.general.interval')}</label>
          {#if managed('interval')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="interval" bind:value={general.interval} spellcheck="false" autocomplete="off"  disabled={managed('interval')}/>
        </div>
        <div class="f">
          <label for="checkpoints">{t('settings.general.checkpoints')}</label>
          {#if managed('checkpoints')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="checkpoints" bind:value={general.checkpoints} spellcheck="false" autocomplete="off"  disabled={managed('checkpoints')}/>
          <span class="note">{t('settings.general.checkpointsNote')}</span>
        </div>
        <div class="f">
          <label for="heartbeat_url">{t('settings.general.heartbeatUrl')}</label>
          {#if managed('heartbeat_url')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="heartbeat_url" bind:value={general.heartbeat_url} spellcheck="false" autocomplete="off"  disabled={managed('heartbeat_url')}/>
          <span class="note">{t('settings.general.heartbeatUrlNote')}</span>
        </div>
        <div class="f">
          <label for="backup_dir">{t('settings.general.backupDir')}</label>
          {#if managed('backup_dir')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="backup_dir" bind:value={general.backup_dir} spellcheck="false" autocomplete="off"  disabled={managed('backup_dir')}/>
          <span class="note">{t('settings.general.backupDirNote')}</span>
        </div>
        <div class="f">
          <label for="backup_max_age">{t('settings.rest.backupMaxAge')}</label>
          {#if managed('backup_max_age')}<span class="pill warn">{t('settings.managed')}</span>{/if}
          <input id="backup_max_age" bind:value={general.backup_max_age} spellcheck="false" autocomplete="off"  disabled={managed('backup_max_age')}/>
        </div>
        <div class="f">
          <label for="github_token">{t('settings.general.githubToken')}</label>
          <input id="github_token" type="password" bind:value={general.github_token} autocomplete="off" disabled={data.general?.github_token?.managed} />
          <span class="note">{t('settings.general.githubTokenNote')}</span>
          {#if data.general?.github_token?.managed}
            <span class="pill warn">{t('settings.managed')}</span>
          {:else}
            <span class="note">{data.general?.github_token?.set ? t('settings.secretSet') : t('settings.secretUnset')}</span>
          {/if}
        </div>
        {#if generalError}
          <p class="alert" role="alert">{generalError}</p>
        {/if}
        <button class="btn" type="submit" disabled={savingGeneral}>
          {#if savingGeneral}{t('settings.saving')}{:else}{t('settings.save')}{/if}
        </button>
      </form>
    </section>
    {/if}
    {#if activeTab === 'advanced'}
    <section class="card" role="tabpanel" id="panel-advanced" aria-labelledby="tab-advanced">
      <header>
        <h2>{t('settings.tabs.advanced')}</h2>
        <span>{t('settings.restartNote')}</span>
      </header>
      <h3 class="more">{t('settings.general.bootstrap')}</h3>
      <dl class="kv">
        <div><dt>{t('settings.general.listen')}</dt><dd>{data.bootstrap?.listen}</dd></div>
        <div><dt>{t('settings.general.dataDir')}</dt><dd>{data.bootstrap?.data_dir}</dd></div>
        <div><dt>{t('settings.general.authHeader')}</dt><dd>{data.bootstrap?.auth_header || t('format.word.none')}</dd></div>
        <div><dt>{t('settings.general.proxySecret')}</dt><dd>{data.bootstrap?.proxy_secret_set ? t('settings.secretSet') : t('settings.secretUnset')}</dd></div>
        <div><dt>{t('settings.general.backupCommand')}</dt><dd>{data.bootstrap?.backup_command_set ? t('settings.secretSet') : t('settings.secretUnset')}</dd></div>
        <div><dt>{t('settings.general.opencodeBin')}</dt><dd>{data.bootstrap?.opencode_bin || t('format.word.none')}</dd></div>
        <div><dt>{t('settings.general.opencodeDataDir')}</dt><dd>{data.bootstrap?.opencode_data_dir || t('format.word.none')}</dd></div>
        <div><dt>{t('settings.general.configPath')}</dt><dd>{data.bootstrap?.config_path}</dd></div>
        <div>
          <dt>{t('settings.rest.lastOnDemandCheck')}</dt>
          <dd>{data.checked_at ? when(data.checked_at) : t('settings.rest.never')}</dd>
        </div>
      </dl>
    </section>
    {/if}
  </div>
{/if}
