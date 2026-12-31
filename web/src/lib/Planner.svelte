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
  let busy = $state(false);
  let dialog = $state(null); // 'apply' | 'schedule'
  let rollbackDialog = $state(null);
  let rollingBack = $state(null);
  let requestId = 0;

  async function load() {
    const id = ++requestId;
    try {
      const json = await apiGet('/api/plan');
      if (id !== requestId) return;
      plan = json;
      if (!windowAt) windowAt = json.window?.at ?? '';
    } catch {
      // The planner card is a proposal, not the page: stay quiet on failure.
      if (id === requestId) plan = null;
    }
  }

  $effect(() => {
    app.refreshTick;
    load();
  });

  const ids = $derived((plan?.batch ?? []).map((step) => step.id));
  const show = $derived(
    Boolean(plan?.enabled && (plan.batch.length > 0 || plan.scheduled || plan.last_outcome?.failed)),
  );

  async function act(path, body, toastKey) {
    busy = true;
    try {
      plan = await apiPost(path, body);
      windowAt = plan.window?.at ?? windowAt;
      toast(t(toastKey));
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

    {#if plan.scheduled}
      <div class="planner-scheduled" role="status">
        <p>{t('planner.scheduled_for', { count: plan.scheduled.ids.length, time: when(plan.scheduled.at) })}</p>
        <button class="btn" type="button" disabled={busy} onclick={cancelScheduled}>
          {t('planner.cancel_scheduled')}
        </button>
      </div>
    {/if}

    {#if plan.last_outcome?.failed}
      <p class="alert planner-alert" role="alert">
        {t('planner.outcome_failed', {
          applied: plan.last_outcome.applied.length,
          remaining: plan.last_outcome.remaining.length,
          error: plan.last_outcome.error ?? '',
        })}
      </p>
      {#each plan.last_outcome.rollback as item (item.id)}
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
            <input id="planner_window" type="time" bind:value={windowAt} />
            <span class="note">{windowSourceLabel(plan.window)}</span>
          </div>
        </div>
        <div class="btns">
          <button class="btn primary" type="button" disabled={busy} onclick={() => (dialog = 'apply')}>
            {t('planner.apply_now', { count: plan.batch.length })}
          </button>
          <button class="btn" type="button" disabled={busy || !windowAt} onclick={() => (dialog = 'schedule')}>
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

  {#if dialog}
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
      onconfirm={() =>
        dialog === 'apply'
          ? act('/api/plan/apply', { ids }, 'planner.toast_applied')
          : act('/api/plan/schedule', { ids, window: windowAt }, 'planner.toast_scheduled')}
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
