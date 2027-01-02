<script>
  import { apiGet, apiPost, app, toast, triggerRefresh } from './state.svelte.js';
  import { when } from './format.js';
  import { t } from './i18n.svelte.js';
  import { exclusionLabel, windowSourceLabel } from './planner.js';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import Link from './Link.svelte';
  import RiskBadge from './RiskBadge.svelte';

  let plan = $state(null);
  let windowAt = $state('');
  let windowEdited = $state(false);
  let busy = $state(false);
  let dialog = $state(null); // 'apply' | 'schedule' | 'dismiss'
  let rollbackDialog = $state(null);
  let rollingBack = $state(null);
  let requestId = 0;
  let wasRunning = false;

  async function load() {
    const id = ++requestId;
    try {
      const json = await apiGet('/api/plan');
      if (id !== requestId) return;
      plan = json;
      // Follow the server's suggestion until the owner edits the time here;
      // a refresh must not silently take their edit back.
      if (!windowEdited) windowAt = json.window?.at ?? '';
      const running = (json.running ?? []).length > 0;
      if (wasRunning && !running) {
        // The batch we were following landed: say how, and let Home catch up.
        const outcome = json.last_outcome;
        if (outcome?.failed) toast(t('planner.toast_failed'), 'error');
        else if (outcome?.expired) toast(t('planner.toast_expired'), 'error');
        else if (outcome && outcome.applied.length === 0 && outcome.dropped?.length)
          toast(t('planner.toast_dropped'), 'error');
        else toast(t('planner.toast_applied'));
        triggerRefresh(0);
      }
      wasRunning = running;
    } catch {
      // The planner card is a proposal, not the page: stay quiet on failure.
      if (id === requestId) plan = null;
    }
  }

  $effect(() => {
    app.refreshTick;
    load();
  });

  const running = $derived((plan?.running ?? []).length > 0);

  // A running batch is followed by polling the plan: the apply request
  // itself answered as soon as the batch started.
  $effect(() => {
    if (!running) return;
    const timer = setInterval(load, 2000);
    return () => clearInterval(timer);
  });

  const outcome = $derived(plan?.last_outcome ?? null);
  const ids = $derived((plan?.batch ?? []).map((step) => step.id));
  const show = $derived(
    Boolean(
      plan?.enabled &&
        (plan.batch.length > 0 || plan.scheduled || plan.last_outcome || running),
    ),
  );

  async function applyNow() {
    busy = true;
    try {
      await apiPost('/api/plan/apply', { ids });
      windowEdited = false;
      toast(t('planner.toast_started'));
      await load();
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
      await load();
    } finally {
      busy = false;
      dialog = null;
    }
  }

  async function schedule() {
    busy = true;
    try {
      plan = await apiPost('/api/plan/schedule', { ids, window: windowAt });
      windowEdited = false;
      windowAt = plan.window?.at ?? windowAt;
      toast(t('planner.toast_scheduled'));
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
      await load();
    } finally {
      busy = false;
      dialog = null;
    }
  }

  async function cancelScheduled() {
    busy = true;
    try {
      await apiPost('/api/plan/cancel');
      toast(t('planner.toast_cancelled'));
      triggerRefresh(0);
      await load();
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      busy = false;
    }
  }

  async function dismissOutcome() {
    busy = true;
    try {
      await apiPost('/api/plan/dismiss');
      await load();
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      busy = false;
      dialog = null;
    }
  }

  async function rollback(item) {
    rollingBack = item.id;
    try {
      await apiPost(`/api/update/${item.id}/rollback`, { reason: 'batch rollback' });
      toast(t('update.toast_rollback'));
      triggerRefresh(0);
      await load();
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      rollingBack = null;
    }
  }
</script>

{#if show}
  <section class="card planner">
    <header>
      <h2>{t('planner.heading')}</h2>
      <span>{t('planner.note')}</span>
    </header>

    {#if running}
      <p class="planner-running" role="status">
        {t('planner.running', { count: plan.running.length })}
      </p>
    {/if}

    {#if plan.scheduled}
      <div class="planner-scheduled" role="status">
        <p>{t('planner.scheduled_for', { count: plan.scheduled.ids.length, time: when(plan.scheduled.at) })}</p>
        <button class="btn" type="button" disabled={busy || running} onclick={cancelScheduled}>
          {t('planner.cancel_scheduled')}
        </button>
      </div>
    {/if}

    {#if outcome}
      {#if outcome.failed}
        <p class="alert planner-alert" role="alert">
          {t('planner.outcome_failed', {
            applied: outcome.applied.length,
            remaining: outcome.remaining.length,
            error: outcome.error ?? '',
          })}
        </p>
      {:else if outcome.applied.length > 0}
        <p class="planner-outcome planner-outcome-ok" role="status">
          {t('planner.outcome_applied', { applied: outcome.applied.length })}
        </p>
      {/if}
      {#if outcome.expired && outcome.dropped?.length}
        <p class="planner-outcome planner-outcome-dropped" role="status">
          {t('planner.outcome_expired', { count: outcome.dropped.length })}
        </p>
      {:else if outcome.dropped?.length}
        <p class="planner-outcome planner-outcome-dropped" role="status">
          {t('planner.outcome_dropped', { count: outcome.dropped.length })}
        </p>
      {/if}
      {#each outcome.rollback as item (item.id)}
        <article class="need planner-rollback">
          <div>
            <h3>{item.name} {item.current_version ?? ''} → {item.restore_version ?? ''}</h3>
            <p>
              {t('planner.rollback_offer', {
                name: item.name,
                current: item.current_version ?? '',
                restore: item.restore_version ?? '',
              })}
            </p>
          </div>
          <div class="btns">
            <button class="btn" type="button" disabled={rollingBack === item.id} onclick={() => (rollbackDialog = item)}>
              {rollingBack === item.id ? t('update.rollback_running') : t('home.rollback')}
            </button>
          </div>
        </article>
      {/each}
      <div class="planner-outcome-foot">
        <button
          class="btn text"
          type="button"
          disabled={busy}
          onclick={() => (outcome.rollback.length > 0 ? (dialog = 'dismiss') : dismissOutcome())}
        >
          {t('planner.dismiss')}
        </button>
      </div>
    {/if}

    {#if plan.batch.length > 0}
      <ol class="planner-steps">
        {#each plan.batch as step, index (step.id)}
          <li class="planner-step">
            <span class="planner-order" aria-hidden="true">{index + 1}</span>
            <div class="planner-step-main">
              {#if step.after.length}
                <div class="planner-badges">
                  <span class="pill">{t('planner.after', { names: step.after.join(', ') })}</span>
                  <RiskBadge risk={step.risk} />
                </div>
              {:else}
                <RiskBadge risk={step.risk} />
              {/if}
              <h3><Link href={`/update/${step.id}`}>{step.name} {step.version ?? ''}</Link></h3>
              <p class="planner-meta">
                <span>{t('planner.restarts', { names: step.restarts.join(', ') })}</span>
                <span>{step.backup ? t('planner.backup_yes') : t('planner.backup_no')}</span>
                <span>{t('planner.rollback_point', { version: step.rollback_to ?? '—' })}</span>
              </p>
            </div>
          </li>
        {/each}
      </ol>

      <div class="planner-foot">
        <div class="planner-window">
          <label for="planner_window">{t('planner.window_label')}</label>
          <div class="planner-window-row">
            <input id="planner_window" type="time" bind:value={windowAt} oninput={() => (windowEdited = true)} />
            <span class="note">{windowSourceLabel(plan.window)}</span>
          </div>
        </div>
        <div class="btns">
          <button class="btn primary" type="button" disabled={busy || running} onclick={() => (dialog = 'apply')}>
            {t('planner.apply_now', { count: plan.batch.length })}
          </button>
          <button class="btn" type="button" disabled={busy || running || !windowAt} onclick={() => (dialog = 'schedule')}>
            {t('planner.schedule', { time: windowAt })}
          </button>
        </div>
      </div>
    {/if}

    {#if plan.excluded.length > 0}
      <details class="planner-excluded">
        <summary>{t('planner.excluded_heading', { count: plan.excluded.length })}</summary>
        <ul>
          {#each plan.excluded as item (item.id)}
            <li>
              <Link href={`/update/${item.id}`}>{item.name}</Link>
              <span>{item.reasons.map(exclusionLabel).join(' · ')}</span>
            </li>
          {/each}
        </ul>
      </details>
    {/if}
  </section>

  {#if dialog === 'apply' || dialog === 'schedule'}
    <ConfirmDialog
      title={dialog === 'apply' ? t('planner.dialog_apply_title') : t('planner.dialog_schedule_title')}
      text={dialog === 'apply'
        ? t('planner.dialog_apply_text', {
            count: plan.batch.length,
            names: plan.batch.map((step) => step.name).join(', '),
          })
        : t('planner.dialog_schedule_text', {
            count: plan.batch.length,
            time: windowAt,
            names: plan.batch.map((step) => step.name).join(', '),
          })}
      confirmLabel={dialog === 'apply' ? t('planner.apply_now', { count: plan.batch.length }) : t('planner.schedule', { time: windowAt })}
      onconfirm={() => (dialog === 'apply' ? applyNow() : schedule())}
      oncancel={() => (dialog = null)}
    />
  {/if}

  {#if dialog === 'dismiss'}
    <ConfirmDialog
      title={t('planner.dialog_dismiss_title')}
      text={t('planner.dialog_dismiss_text')}
      confirmLabel={t('planner.dismiss')}
      onconfirm={dismissOutcome}
      oncancel={() => (dialog = null)}
    />
  {/if}

  {#if rollbackDialog}
    <ConfirmDialog
      title={t('update.dialog_rollback_title', { name: rollbackDialog.name })}
      text={t('update.dialog_rollback_versions', {
        name: rollbackDialog.name,
        current: rollbackDialog.current_version ?? '',
        restore: rollbackDialog.restore_version ?? '',
      })}
      confirmLabel={t('update.dialog_rollback_confirm')}
      onconfirm={() => {
        const item = rollbackDialog;
        rollbackDialog = null;
        rollback(item);
      }}
      oncancel={() => (rollbackDialog = null)}
    />
  {/if}
{/if}
