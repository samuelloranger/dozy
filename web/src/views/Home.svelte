<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { when } from '../lib/format.js';
  import { t } from '../lib/i18n.svelte.js';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Loading from '../lib/Loading.svelte';
  import Night from '../lib/Night.svelte';
  import Planner from '../lib/Planner.svelte';
  import DeployTable from '../lib/DeployTable.svelte';
  import UpdateTable from '../lib/UpdateTable.svelte';
  import Icon from '../lib/Icon.svelte';
  import Link from '../lib/Link.svelte';
  import Pill from '../lib/Pill.svelte';
  import RiskBadge from '../lib/RiskBadge.svelte';
  import ConfirmDialog from '../lib/ConfirmDialog.svelte';
  import { verdictLabel, verdictPillClass, verifyReasonLabel } from '../lib/verify.js';

  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let requestingCheck = $state(false);
  let holding = $state(null);
  let rollingBack = $state(null);
  let rollbackDialog = $state(null);
  let rollbackReason = $state('');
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
    setTitle(t('home.title'));
  });

  async function checkNow() {
    if (requestingCheck) return;
    requestingCheck = true;
    try {
      await apiPost('/api/check');
      triggerRefresh(0);
      toast(t('home.check_started'));
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      requestingCheck = false;
    }
  }

  // The dated snooze is the default defer action; other lengths and skip
  // live on the update page, one tap away through "View and decide".
  async function snoozeWeek(id) {
    holding = id;
    try {
      await apiPost(`/api/update/${id}/snooze`, { days: 7 });
      toast(t('home.snoozed_toast'));
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      holding = null;
    }
  }

  // Rollback straight from the failed/degraded card (#8): confirm the
  // service and the restored version, capture an optional reason for the
  // decisions audit, then reuse the same rollback endpoint as the detail.
  function askRollback(item) {
    rollbackReason = '';
    rollbackDialog = item;
  }

  async function confirmRollback() {
    const item = rollbackDialog;
    rollbackDialog = null;
    if (!item) return;
    rollingBack = item.id;
    try {
      await apiPost(`/api/update/${item.id}/rollback`, { reason: rollbackReason.trim() || undefined });
      toast(t('update.toast_rollback'));
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      rollingBack = null;
    }
  }

  const checking = $derived(Boolean(data?.checking || requestingCheck));
  const attentionCount = $derived((data?.attention?.length ?? 0) + (data?.failed_deploys ?? 0));
  const blindLabel = (item) => {
    if (!item.proof && !item.notes) return t('home.blind_none');
    if (!item.proof) return t('home.blind_no_probe');
    return t('home.blind_no_notes');
  };
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <ErrorBox message={error} retry={load} />
{:else}
  <div class="title">
    <h1>{t('home.heading')}</h1>
    {#if attentionCount === 0}
      <span class="pill pos">{t('home.nothing_to_fix')}</span>
    {:else}
      <span class="pill warn">{t('home.attention_count', { count: attentionCount })}</span>
    {/if}
    <span class="grow"></span>
    <button class="btn" type="button" disabled={checking} onclick={checkNow}>
      {#if checking}{t('home.checking')}{:else}{t('home.check_now')}{/if}
    </button>
  </div>
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}
  {#if data.check}
    <p class="note">{t('home.checked_at', { time: when(data.check.at), report: data.check.report })}</p>
  {/if}
  {#if data.recent.seen === 0}
    <p class="lede">{t('home.recent_none')}</p>
  {:else if attentionCount > 0}
    <p class="lede">{t('home.recent_names', { names: [...new Set(data.recent.items.map((item) => item.name))].join(', ') })}</p>
  {/if}

  {#snippet attentionCard()}
    <section class="card">
      <header><h2>{t('home.attention_heading')}</h2></header>
      {#each data.attention as item (item.id)}
        <article class="need">
          <div>
            <Pill status={item.status} />
            {#if item.verification?.verdict}
              <span class={verdictPillClass(item.verification.verdict)}>{verdictLabel(item.verification.verdict)}</span>
            {/if}
            <RiskBadge risk={item.risk} />
            <h3>{item.name} {item.version}</h3>
            <p>{item.reason}</p>
            {#if item.verification?.recommend_rollback}
              <p class="alert" role="alert">
                {t('home.rollback_recommended', { reason: verifyReasonLabel(item.verification.reason) })}
              </p>
            {:else if item.status === 'failed' && item.can_rollback}
              <p>{t('home.rollback_failed_card')}</p>
            {/if}
          </div>
          <div class="btns">
            <Link href={`/update/${item.id}`} class="btn">
              {#if item.status === 'pending'}{t('home.view_decide')}{:else}{t('home.view_proof')}{/if}
            </Link>
            {#if item.status === 'pending'}
              <button
                class="btn"
                type="button"
                disabled={holding === item.id}
                onclick={() => snoozeWeek(item.id)}
              >
                {#if holding === item.id}{t('home.snoozing')}{:else}{t('home.snooze_week')}{/if}
              </button>
            {/if}
            {#if item.can_rollback}
              <button
                class="btn primary"
                type="button"
                disabled={rollingBack === item.id}
                onclick={() => askRollback(item)}
              >
                {#if rollingBack === item.id}{t('update.rollback_running')}{:else}{t('home.rollback')}{/if}
              </button>
            {/if}
          </div>
        </article>
      {/each}
    </section>
  {/snippet}

  {#snippet pinsCard()}
    {#if data.pins_expiring?.length}
      <section class="card">
        <header><h2>{t('home.pins_heading')}</h2><span>{t('home.pins_note')}</span></header>
        <dl class="kv">
          {#each data.pins_expiring as pin (pin.key)}
            <div>
              <dt><Link href={`/service/${pin.key}`}>{pin.name}</Link></dt>
              <dd>
                <span class="pill warn">{t('service.pin_until', { time: when(pin.until) })}</span>
                {#if pin.reason}<span class="sub">{pin.reason}</span>{/if}
              </dd>
            </div>
          {/each}
        </dl>
      </section>
    {/if}
  {/snippet}

  {#snippet deploysCard()}
    {#if data.deploys.length > 0}
      <section class="card">
        <header><h2>{t('home.deploys_heading')}</h2><span>{t('home.deploys_window')}</span></header>
        <DeployTable deploys={data.deploys} />
      </section>
    {/if}
  {/snippet}

  {#snippet scheduledCard()}
    {#if data.scheduled.length > 0}
      <section class="card">
        <header><h2>{t('home.scheduled_heading')}</h2><span>{t('home.scheduled_note')}</span></header>
        <UpdateTable updates={data.scheduled} />
      </section>
    {/if}
  {/snippet}

  {#snippet kpisBlock()}
    <dl class="kpis">
      <div><dt>{t('home.kpi_seen')}</dt><dd>{data.recent.seen}</dd><small>{t('home.kpi_seen_window')}</small></div>
      <div>
        <dt>{t('home.kpi_ok')}</dt>
        <dd>{data.recent.ok}</dd>
        <small>{t('home.kpi_untested', { count: data.recent.untested })}</small>
      </div>
      <div>
        <dt>{t('home.kpi_watching')}</dt>
        <dd>{data.recent.watching}</dd>
        <small>{t('home.kpi_watching_note')}</small>
      </div>
      <div class={data.recent.failed > 0 ? 'bad' : undefined}>
        <dt>{t('home.kpi_failed')}</dt>
        <dd>{data.recent.failed}</dd>
        <small>{t('home.kpi_rolled_back', { count: data.recent.rolled_back })}</small>
      </div>
    </dl>
  {/snippet}

  {#snippet nightBlind()}
    <div class="cols">
      <Night night={data.night} />
      <section class="card">
        <header><h2>{t('home.blind_heading')}</h2><span>{t('home.blind_note')}</span></header>
        {#if data.blind.first.length === 0}
          <p>{t('home.blind_empty')}</p>
        {:else}
          <dl class="kv">
            {#each data.blind.first as item (item.name)}
              <div>
                <dt>{item.name}</dt>
                <dd><span class="pill warn">{blindLabel(item)}</span></dd>
              </div>
            {/each}
          </dl>
          <p class="more"><Link href="/services?tab=blind" class="btn">{t('home.blind_view_all', { count: data.blind.total })}</Link></p>
        {/if}
      </section>
    </div>
  {/snippet}

  {#snippet verdictsCard()}
    <section class="card">
      <header><h2>{t('home.verdicts_heading')}</h2><span>{t('home.verdicts_window')}</span></header>
      {#if data.verdicts.length === 0}
        <div class="empty">
          <b>{t('home.verdicts_empty_title')}</b>
          {t('home.verdicts_empty_text')}
        </div>
      {:else}
        <UpdateTable updates={data.verdicts} />
      {/if}
    </section>
  {/snippet}

  {#if attentionCount === 0}
    <!-- Nothing to decide: one calm card, the rest behind a disclosure.
         Scheduled updates stay visible: Dozy will act on its own. -->
    <div class="stack">
      <section class="card all-clear">
        <span class="all-clear-mark" aria-hidden="true"><Icon name="check" /></span>
        <h2>{t('home.all_clear_title')}</h2>
        <p>{t('home.all_clear_body')}</p>
        {#if data.blind.total > 0}
          <p class="note">
            {t('home.all_clear_blind', { count: data.blind.total })}
            <Link href="/services?tab=blind">{t('home.blind_view_all', { count: data.blind.total })}</Link>
          </p>
        {/if}
      </section>
      {@render scheduledCard()}
      <Planner />
      {#if data.recent.items.length > 0}
        <section class="card">
          <header><h2>{t('home.recent_heading')}</h2></header>
          <UpdateTable updates={data.recent.items} />
        </section>
      {/if}
      {@render pinsCard()}
      <details class="home-details">
        <summary>{t('home.all_clear_details')}</summary>
        <div class="stack">
          {@render deploysCard()}
          {@render verdictsCard()}
          {@render kpisBlock()}
          {@render nightBlind()}
        </div>
      </details>
    </div>
  {:else}
    <!-- Decisions first, verdicts next; KPIs and the night no longer push
         them below the fold on mobile. -->
    <div class="stack">
      {@render attentionCard()}
      <Planner />
      {@render pinsCard()}
      {@render scheduledCard()}
      {@render deploysCard()}
      {@render verdictsCard()}
      {@render kpisBlock()}
      {@render nightBlind()}
    </div>
  {/if}
  {#if rollbackDialog}
    <ConfirmDialog
      title={t('update.dialog_rollback_title', { name: rollbackDialog.name })}
      text={t('update.dialog_rollback_versions', {
        name: rollbackDialog.name,
        current: rollbackDialog.current_version,
        restore: rollbackDialog.restore_version,
      })}
      confirmLabel={t('update.dialog_rollback_confirm')}
      onconfirm={confirmRollback}
      oncancel={() => (rollbackDialog = null)}
    >
      <label class="f">
        <span>{t('update.rollback_reason_label')}</span>
        <input type="text" bind:value={rollbackReason} maxlength="500" placeholder={t('update.rollback_reason_placeholder')} />
      </label>
    </ConfirmDialog>
  {/if}
{/if}
