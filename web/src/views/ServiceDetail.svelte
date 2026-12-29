<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, navigate, setSaved, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { when, word } from '../lib/format.js';
  import { t } from '../lib/i18n.svelte.js';
  import ConfirmDialog from '../lib/ConfirmDialog.svelte';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import SaveBar from '../lib/SaveBar.svelte';
  import Toggle from '../lib/Toggle.svelte';
  import Loading from '../lib/Loading.svelte';
  import Pill from '../lib/Pill.svelte';

  let { project, service } = $props();

  const key = $derived(`${project}/${service}`);
  const apiBase = $derived(`/api/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);
  const pageBase = $derived(`/service/${encodeURIComponent(project)}/${encodeURIComponent(service)}`);

  const lanes = [
    ['auto', 'service.lane_auto'],
    ['ask', 'service.lane_ask'],
    ['never', 'service.lane_never'],
  ];

  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let waitingForCheck = $state(false);
  let saving = $state(false);
  let bumping = $state(false);
  let bumpError = $state('');
  let bumpDialog = $state(null);
  let pinDialog = $state(false);
  let pinDate = $state('');
  let pinReason = $state('');
  let pinError = $state('');
  let pinning = $state(false);
  let formError = $state('');
  let formLoaded = false;
  let snapshot = $state(null);
  let form = $state({ lane: 'ask', probe: '', notes: '', min_age: '', ignore: 'no', backup: '' });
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
        toast(t('service.check_done'));
      }
      if (!formLoaded || JSON.stringify(form) === snapshot) {
        form.lane = json.settings.lane;
        form.probe = json.settings.probe;
        form.notes = json.settings.notes;
        form.min_age = json.settings.min_age;
        form.ignore = json.settings.ignore ?? 'no';
        form.backup = json.settings.backup ?? '';
        formLoaded = true;
        snapshot = JSON.stringify(form);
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
    setTitle(t('service.title'));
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
    const major = data.newer.major ? ` ${t('service.bump_major_note')}` : '';
    bumpDialog = {
      tag: data.newer.latest,
      title: t('service.bump_dialog_title', { name: data.name, version: data.newer.latest }),
      text:
        t('service.bump_dialog_text', { current: data.newer.current, latest: data.newer.latest }) + major,
      confirmLabel: bumping
        ? t('service.bump_downloading')
        : t('service.bump_to', { version: data.newer.latest }),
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
      toast(t('service.bump_started', { version: tag }));
      triggerRefresh(0);
      if (result?.id) navigate(`/update/${result.id}`);
    } catch (e) {
      bumpError = e instanceof Error ? e.message : String(e);
      toast(bumpError, 'error');
    } finally {
      bumping = false;
    }
  }

  function revert() {
    Object.assign(form, JSON.parse(snapshot));
    formError = '';
  }

  const pinMaxDays = $derived(data?.pin_max_days ?? 90);

  function dateInputValue(daysFromNow) {
    const date = new Date(Date.now() + daysFromNow * 86400000);
    const pad = (n) => String(n).padStart(2, '0');
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  }

  function askPin() {
    pinDate = dateInputValue(30);
    pinReason = '';
    pinError = '';
    pinDialog = true;
  }

  async function confirmPin() {
    if (pinning) return;
    // End of the chosen local day: the pin covers that whole day. The
    // server caps a pin at exactly max days from now, so a date max days
    // out clamps to that cap instead of rejecting its own preset.
    const nowSeconds = Math.floor(Date.now() / 1000);
    const cap = nowSeconds + pinMaxDays * 86400;
    let until = Math.floor(new Date(`${pinDate}T23:59:59`).getTime() / 1000);
    if (pinDate && pinDate <= dateInputValue(pinMaxDays) && until > cap) until = cap;
    if (!pinDate || !Number.isFinite(until) || until <= nowSeconds || until > cap) {
      pinError = t('service.pin_invalid_date', { max: pinMaxDays });
      return;
    }
    pinning = true;
    pinError = '';
    try {
      await apiPost(`${apiBase}/pin`, { until, reason: pinReason.trim() || undefined });
      pinDialog = false;
      toast(t('service.toast_pin', { time: when(until) }));
      triggerRefresh(0);
    } catch (e) {
      pinError = e instanceof Error ? e.message : String(e);
    } finally {
      pinning = false;
    }
  }

  async function unpin() {
    if (pinning) return;
    pinning = true;
    try {
      await apiPost(`${apiBase}/unpin`, {});
      toast(t('service.toast_unpin'));
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      pinning = false;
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
        ignore: form.ignore,
        backup: form.backup,
      });
      toast(result?.note || t('common.saved.title'));
      formLoaded = false;
      await load();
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
  <p class="crumb"><Link href="/services">{t('service.crumb_services')}</Link></p>
  <ErrorBox message={error} retry={load} />
{:else}
  <p class="crumb"><Link href="/services">{t('service.crumb_services')}</Link> / {data.name}</p>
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
      {#if checking}{t('service.checking')}{:else}{t('service.check_service')}{/if}
    </button>
    <Link href={`${pageBase}/restart`} class="btn">{t('service.restart')}</Link>
  </div>

  <div class="stack">
    {#if data.pending}
      <section class="card">
        <header>
          <h2>{t('service.pending_heading')}</h2>
          <Pill status="pending" />
        </header>
        <p>{data.pending.reason}</p>
        {#if data.pending.error}
          <p class="alert" role="alert">{data.pending.error}</p>
        {/if}
        <p class="more"><Link href={`/update/${data.pending.id}`} class="btn">{t('service.view_apply')}</Link></p>
      </section>
    {/if}

    {#if data.newer}
      <section class="card">
        <header>
          <h2>{t('service.newer_heading')}</h2>
          <span>{t('service.newer_note')}</span>
        </header>
        <p>
          <span class="mono">{data.newer.current}</span> →
          <span class="mono">{data.newer.latest}</span>. {t('service.newer_text')}
        </p>
        {#if data.newer.major}
          <p class="alert">
            {t('service.newer_major_alert')}
          </p>
        {/if}
        {#if bumpError}
          <p class="alert" role="alert">{bumpError}</p>
        {/if}
        <div class="btns actions">
          {#if data.pin}
            <p class="note">{t('service.bump_pinned')}</p>
          {:else}
            <button class="btn primary" type="button" disabled={bumping} onclick={askBump}>
            {#if bumping}{t('service.bump_downloading')}{:else}{t('service.bump_to', { version: data.newer.latest })}{/if}
          </button>
          {/if}
          {#if data.pending}
            <Link href={`/update/${data.pending.id}`} class="btn">{t('service.view_update')}</Link>
          {/if}
        </div>
      </section>
    {/if}

    <section class="card">
      <header>
        <h2>{t('service.settings_heading')}</h2>
        <span>{t('service.settings_note')}</span>
      </header>
      <form onsubmit={save}>
        <div class="f">
          <label for="lane">{t('service.lane_label')}</label>
          <select id="lane" name="lane" bind:value={form.lane}>
            {#each lanes as [value, text] (value)}
              <option {value}>{t(text)}</option>
            {/each}
          </select>
        </div>
        <div class="f">
          <span><b>{t('service.pin_label')}</b></span>
          <span class="note">{t('service.pin_hint', { max: pinMaxDays })}</span>
          <span class="pin-row">
            {#if data.pin}
              <span class={data.pin.expiring_soon ? 'pill warn' : 'pill'}>
                {t('service.pin_until', { time: when(data.pin.until) })}
              </span>
              {#if data.pin.expiring_soon}<span class="pill warn">{t('service.pin_expiring_soon')}</span>{/if}
              {#if data.pin.reason}<span class="note">{data.pin.reason}</span>{/if}
              <button class="btn" type="button" disabled={pinning} onclick={askPin}>{t('service.pin_button')}</button>
              <button class="btn" type="button" disabled={pinning} onclick={unpin}>
                {#if pinning}{t('service.unpin_running')}{:else}{t('service.unpin')}{/if}
              </button>
            {:else}
              <button class="btn" type="button" disabled={pinning} onclick={askPin}>{t('service.pin_button')}</button>
            {/if}
          </span>
        </div>
        <div class="f">
          <label for="probe">{t('service.probe_label')}</label>
          <input id="probe" name="probe" bind:value={form.probe} spellcheck="false" autocomplete="off" />
          <span class="note">{t('service.probe_hint')}</span>
        </div>
        <div class="f">
          <label for="notes">{t('service.notes_label')}</label>
          <input id="notes" name="notes" bind:value={form.notes} spellcheck="false" autocomplete="off" />
          <span class="note">{t('service.notes_hint')}</span>
        </div>
        <div class="f">
          <label for="min_age">{t('service.min_age_label')}</label>
          <input id="min_age" name="min_age" bind:value={form.min_age} spellcheck="false" autocomplete="off" />
          <span class="note">{t('service.min_age_hint')}</span>
        </div>
        <div class="f">
          <label for="ignore">{t('service.ignore_label')}</label>
          <Toggle id="ignore" bind:value={form.ignore} />
        </div>
        <div class="f">
          <label for="backup">{t('service.backup_label')}</label>
          <input id="backup" name="backup" bind:value={form.backup} spellcheck="false" autocomplete="off" />
          <span class="note">{t('service.backup_hint')}</span>
        </div>
        {#if formError}
          <p class="alert" role="alert">{formError}</p>
        {/if}
        <SaveBar dirty={snapshot !== null && JSON.stringify(form) !== snapshot} {saving} onrevert={revert} />
      </form>
    </section>

    <section class="card">
      <header>
        <h2>{t('service.logs_heading')}</h2>
        <span>{t('service.logs_note')}</span>
      </header>
      {#if !data.logs}
        <p class="note">{t('service.logs_empty')}</p>
      {:else}
        <pre class="logs">{data.logs}</pre>
      {/if}
    </section>
  </div>

  {#if pinDialog}
    <ConfirmDialog
      title={t('service.dialog_pin_title', { name: data.name })}
      text={t('service.dialog_pin_text', { max: pinMaxDays })}
      confirmLabel={pinning ? t('service.pin_running') : t('service.pin_confirm')}
      confirmDisabled={pinning}
      onconfirm={confirmPin}
      oncancel={() => (pinDialog = false)}
    >
      <div class="btns">
        {#each [7, 30, 90] as days (days)}
          <button class="btn" type="button" onclick={() => (pinDate = dateInputValue(days))}>
            {t('service.pin_preset_days', { days })}
          </button>
        {/each}
      </div>
      <label class="f">
        <span>{t('service.pin_date_label')}</span>
        <input type="date" bind:value={pinDate} min={dateInputValue(1)} max={dateInputValue(pinMaxDays)} />
      </label>
      <label class="f">
        <span>{t('service.pin_reason_label')}</span>
        <input type="text" bind:value={pinReason} maxlength="500" placeholder={t('service.pin_reason_placeholder')} />
      </label>
      {#if pinError}
        <p class="alert" role="alert">{pinError}</p>
      {/if}
    </ConfirmDialog>
  {/if}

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
