<script>
  import { onMount } from 'svelte';
  import { apiGet, apiPost, app, setTitle, toast, triggerRefresh } from '../lib/state.svelte.js';
  import { when, word } from '../lib/format.js';
  import { guardLabel } from '../lib/decisions.js';
  import { riskLevelLabel, riskPillClass, riskReasonLabel } from '../lib/risk.js';
  import { t } from '../lib/i18n.svelte.js';
  import ConfirmDialog from '../lib/ConfirmDialog.svelte';
  import DecisionTable from '../lib/DecisionTable.svelte';
  import ErrorBox from '../lib/ErrorBox.svelte';
  import Link from '../lib/Link.svelte';
  import Loading from '../lib/Loading.svelte';
  import Pill from '../lib/Pill.svelte';
  import { evidenceLabel, verdictLabel, verdictPillClass, verifyReasonLabel } from '../lib/verify.js';

  let { id } = $props();
  let data = $state(null);
  let error = $state('');
  let loading = $state(true);
  let acting = $state(null);
  let dialog = $state(null);
  let forceReason = $state('');
  let skipReason = $state('');
  let rollbackReason = $state('');
  let snoozeOpen = $state(false);
  let typedName = $state('');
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
    setTitle(t('update.title'));
  });

  function can(action) {
    return data?.actions?.includes(action) ?? false;
  }

  const messages = {
    hold: 'update.toast_hold',
    release: 'update.toast_release',
    backup: 'update.toast_backup',
    apply: 'update.toast_apply',
    force: 'update.toast_force',
    rollback: 'update.toast_rollback',
    skip: 'update.toast_skip',
    unskip: 'update.toast_unskip',
    unsnooze: 'update.toast_unsnooze',
  };

  async function perform(action, body = undefined, message = undefined) {
    dialog = null;
    snoozeOpen = false;
    acting = action;
    try {
      const payload =
        body ??
        (action === 'force'
          ? { reason: forceReason.trim() || undefined, guards: data.guards }
          : action === 'skip'
            ? { reason: skipReason.trim() || undefined }
            : action === 'rollback'
              ? { reason: rollbackReason.trim() || undefined }
              : undefined);
      await apiPost(`/api/update/${id}/${action}`, payload);
      toast(message ?? t(messages[action] ?? 'update.toast_action_sent'));
      triggerRefresh(0);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      acting = null;
    }
  }

  function snooze(days) {
    perform('snooze', { days }, t('update.toast_snooze', { count: days }));
  }

  function run(action) {
    if ((action === 'apply' || action === 'backup') && data.guards?.length > 0) {
      forceReason = '';
      typedName = '';
      dialog = {
        action: 'force',
        backup: action === 'backup',
        title: t('update.dialog_force_title', { name: data.name, version: data.version }),
        text: t('update.dialog_force_text'),
        confirmLabel: t(action === 'backup' ? 'update.backup_then_force' : 'update.force_apply'),
      };
      return;
    }
    if (action === 'apply' || action === 'backup') {
      dialog = {
        action,
        title: t('update.dialog_apply_title', { name: data.name, version: data.version }),
        text: t('update.dialog_apply_text'),
        confirmLabel: t(action === 'backup' ? 'update.backup_then_apply' : 'update.apply_version'),
      };
      return;
    }
    if (action === 'skip') {
      skipReason = '';
      dialog = {
        action,
        title: t('update.dialog_skip_title', { name: data.name, version: data.version }),
        text: t('update.dialog_skip_text'),
        confirmLabel: t('update.skip_confirm'),
      };
      return;
    }
    if (action === 'rollback') {
      rollbackReason = '';
      dialog = {
        action,
        title: t('update.dialog_rollback_title', { name: data.name }),
        text: t('update.dialog_rollback_versions', {
          name: data.name,
          current: data.current_version ?? data.version,
          restore: data.restore_version ?? '',
        }),
        confirmLabel: t('update.dialog_rollback_confirm'),
      };
      return;
    }
    perform(action);
  }
</script>

{#if !data && loading}
  <Loading />
{:else if !data}
  <p class="crumb"><Link href="/">{t('update.crumb_home')}</Link></p>
  <ErrorBox message={error} retry={load} />
{:else}
  <p class="crumb"><Link href="/">{t('update.crumb_home')}</Link> / {data.name}</p>
  <div class="title">
    <h1>{data.name} {data.version}</h1>
    <Pill status={data.status} />
  </div>

  {#if data.busy}
    <p class="lede" role="status">{t('update.busy')}</p>
  {:else if data.actions?.length}
    <div class="btns actions">
      {#if can('backup')}
        <button class="btn primary" type="button" disabled={acting !== null} onclick={() => run('backup')}>
          {#if acting === 'backup'}{t('update.backup_running')}{:else}{t('update.backup_then_apply')}{/if}
        </button>
      {:else if can('apply')}
        <button class="btn primary" type="button" disabled={acting !== null} onclick={() => run('apply')}>
          {#if acting === 'apply'}{t('update.apply_running')}{:else}{t('update.apply_version')}{/if}
        </button>
      {/if}
      {#if data.pinned}
        <p class="note">{t('update.pinned_note')}</p>
      {/if}
      {#if can('unsnooze')}
        <button class="btn primary" type="button" disabled={acting !== null} onclick={() => perform('unsnooze')}>
          {#if acting === 'unsnooze'}{t('update.unsnooze_running')}{:else}{t('update.unsnooze')}{/if}
        </button>
      {/if}
      {#if can('unskip')}
        <button class="btn primary" type="button" disabled={acting !== null} onclick={() => perform('unskip')}>
          {#if acting === 'unskip'}{t('update.unskip_running')}{:else}{t('update.unskip')}{/if}
        </button>
      {/if}
      {#if can('snooze')}
        <span class="menu-wrap">
          <button
            class="btn"
            type="button"
            disabled={acting !== null}
            aria-haspopup="menu"
            aria-expanded={snoozeOpen}
            onclick={() => (snoozeOpen = !snoozeOpen)}
          >
            {#if acting === 'snooze'}{t('update.snooze_running')}{:else}{t('update.snooze')} ▾{/if}
          </button>
          {#if snoozeOpen}
            <span class="menu" role="menu" aria-label={t('update.snooze_menu_label')}>
              {#each data.snooze_days ?? [1, 7, 30] as days (days)}
                <button type="button" role="menuitem" onclick={() => snooze(days)}>
                  {t(`update.snooze_${days}`)}
                </button>
              {/each}
            </span>
          {/if}
        </span>
      {/if}
      {#if can('skip')}
        <button class="btn" type="button" disabled={acting !== null} onclick={() => run('skip')}>
          {#if acting === 'skip'}{t('update.skip_running')}{:else}{t('update.skip')}{/if}
        </button>
      {/if}
      {#if can('release')}
        <button class="btn" type="button" disabled={acting !== null} onclick={() => run('release')}>
          {#if acting === 'release'}{t('update.release_running')}{:else}{t('update.release')}{/if}
        </button>
      {/if}
      {#if can('rollback')}
        <button class="btn" type="button" disabled={acting !== null} onclick={() => run('rollback')}>
          {#if acting === 'rollback'}{t('update.rollback_running')}{:else}{t('update.rollback_button')}{/if}
        </button>
      {/if}
    </div>
  {/if}

  {#if data.status === 'snoozed' && data.defer_until}
    <p class="callout" role="status">{t('update.snoozed_until', { time: when(data.defer_until) })}</p>
  {:else if data.status === 'skipped'}
    <p class="callout" role="status">{t('update.skipped_note')}</p>
  {:else if data.reason}
    <p class="lede">{data.reason}</p>
  {/if}
  {#if data.last_error && !data.busy}
    <p class="alert" role="alert">{t('update.last_error', { error: data.last_error })}</p>
  {/if}
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {/if}

  <div class="stack">
    <div class="cols">
      <div class="column">
        <section class="card">
          <header>
            <h2>{t('update.changes_heading')}</h2>
            {#if data.notes_kind === 'releases'}<span>{t('update.changes_all_versions')}</span>{/if}
            {#if data.summary && data.notes_kind !== 'rebuild'}<span>{t('update.summary_ai')}</span>{/if}
          </header>
          {#if data.summary}
            <p>{data.summary}</p>
          {:else if data.notes_kind === 'none'}
            <div class="empty">
              <b>{t('update.no_notes_title')}</b>
              {t('update.no_notes_text')}
            </div>
          {:else if data.brain_error}
            <div class="empty">
              <b>{t('update.summary_unavailable')}</b>
              {data.brain_error}
            </div>
          {:else if data.no_summarizer && data.has_notes_url}
            <p>{t('update.no_summarizer')}</p>
          {:else}
            <p class="note">{t('update.notes_searching')}</p>
          {/if}
          {#if data.notes_url}
            <p class="more">
              <a href={data.notes_url} target="_blank" rel="noopener noreferrer">
                {#if data.notes_kind === 'commits'}{t('update.view_commits')}{:else}{t('update.read_notes')}{/if}
              </a>
            </p>
          {/if}
        </section>

        {#if data.risk_assessment}
          <section class="card risk-card">
            <header><h2>{t('update.risk_heading')}</h2><span>{t('update.risk_heading_note')}</span></header>
            <p class="risk-head">
              <span class={riskPillClass(data.risk_assessment.level)}>{riskLevelLabel(data.risk_assessment.level)}</span>
              {#if data.risk_assessment.score !== null && data.risk_assessment.score !== undefined}
                <b class="risk-score">{t('update.risk_score', { score: data.risk_assessment.score })}</b>
              {/if}
            </p>
            {#if data.risk_assessment.level === 'unknown'}
              <p>{data.risk_assessment.reasons?.includes('not_analyzed') ? t('update.risk_pending_text') : t('update.risk_unknown_text')}</p>
            {/if}
            {#if data.risk_assessment.reasons?.length}
              <ul class="risk-reasons">
                {#each data.risk_assessment.reasons as code (code)}
                  <li>{riskReasonLabel(code)}</li>
                {/each}
              </ul>
            {/if}
            {#each (data.risk_assessment.findings ?? []).filter((f) => !data.breaking?.includes(f.quote)) as finding}
              <blockquote>
                “{finding.quote}”
                <footer>{riskReasonLabel(finding.code)}</footer>
              </blockquote>
            {/each}
            {#if data.risk_assessment.score !== null && data.risk_assessment.score !== undefined && ['pending', 'held', 'snoozed'].includes(data.state)}
              <p class="note">
                {#if data.risk_assessment.holds}
                  {t('update.risk_holds', { threshold: data.risk_assessment.threshold })}
                {:else}
                  {t('update.risk_below', { threshold: data.risk_assessment.threshold })}
                {/if}
              </p>
            {/if}
          </section>
        {/if}

        {#if data.breaking.length > 0}
          <section class="card">
            <header><h2>{t('update.breaking_heading')}</h2><span>{t('update.breaking_note')}</span></header>
            {#each data.breaking as quote}
              <blockquote>“{quote}”</blockquote>
            {/each}
          </section>
        {/if}
      </div>

      <section class="card">
        <header><h2>{t('update.facts_heading')}</h2></header>
        <dl class="kv">
          <div><dt>{t('update.fact_image')}</dt><dd class="mono">{data.image_ref}</dd></div>
          <div><dt>{t('update.fact_before')}</dt><dd class="mono">{data.before}</dd></div>
          <div><dt>{t('update.fact_after')}</dt><dd class="mono">{data.after}</dd></div>
          {#if data.applied_at}
            <div><dt>{t('update.fact_applied')}</dt><dd>{when(data.applied_at)}</dd></div>
          {/if}
          <div><dt>{t('update.fact_seen')}</dt><dd>{when(data.detected_at)}</dd></div>
        </dl>
      </section>
    </div>

    <!-- Only when there is something to say: a verdict, or a watch still to be judged. -->
    {#if data.verification?.verdict || (data.status === 'watching' && data.verification?.at == null)}
      <section class="card">
        <header><h2>{t('update.verification_heading')}</h2><span>{t('update.verification_note')}</span></header>
        {#if data.verification.verdict}
          <p class="risk-head">
            <span class={verdictPillClass(data.verification.verdict)}>{verdictLabel(data.verification.verdict)}</span>
            <b>{verifyReasonLabel(data.verification.reason)}</b>
          </p>
          {#if data.verification.recommend_rollback}
            <p class="alert" role="alert">{t('update.verification_recommended')}</p>
          {/if}
          {#if data.verification.evidence?.length}
            <ul class="risk-reasons">
              {#each data.verification.evidence as code (code)}
                <li>{evidenceLabel(code)}</li>
              {/each}
            </ul>
          {/if}
          {#if data.verification.at}
            <p class="note">
              {t('update.verification_window', { seconds: data.verification.window_seconds ?? '', time: when(data.verification.at) })}
            </p>
          {/if}
        {:else}
          <p class="note">{t('update.verification_pending')}</p>
        {/if}
      </section>
    {/if}

    {#if data.checkpoints}
      <section class="card">
        <header><h2>{t('update.checkpoints_heading')}</h2></header>
        <table>
          <thead>
            <tr><th>{t('update.col_moment')}</th><th>{t('update.col_result')}</th><th>{t('update.col_restarts')}</th><th>{t('update.col_health')}</th></tr>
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
                    <span class="pill pos">{t('update.result_passed')}</span>
                  {:else if checkpoint.result === 'nothing_wrong'}
                    <span class="pill">{t('update.result_nothing_wrong')}</span>
                  {:else if checkpoint.result === 'stopped'}
                    <span class="pill">{t('update.result_stopped')}</span>
                  {:else if checkpoint.result === 'unmeasured'}
                    <span class="note">{t('update.result_unmeasured')}</span>
                  {:else if checkpoint.result === 'failed'}
                    <span class="pill neg">{t('update.result_failed')}</span>
                  {:else}
                    <span class="note">{t(data.status === 'watching' ? 'update.result_upcoming' : 'update.result_unmeasured')}</span>
                  {/if}
                </td>
                <td data-l={t('update.col_restarts')}>{checkpoint.restarts ?? '—'}</td>
                <td data-l={t('update.col_health')}>
                  {#if checkpoint.health === ''}
                    {t('update.health_none')}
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

    <section class="card">
      <header><h2>{t('update.decisions_heading')}</h2><span>{t('update.decisions_note')}</span></header>
      {#if data.decisions?.length}
        <DecisionTable decisions={data.decisions} showService={false} />
      {:else}
        <p class="note">{t('update.decisions_empty')}</p>
      {/if}
    </section>

    {#if data.log_excerpt}
      <section class="card">
        <header><h2>{t('update.proof_heading')}</h2><span>{t('update.proof_note')}</span></header>
        <pre>{data.log_excerpt}</pre>
      </section>
    {/if}
  </div>

  {#if dialog}
    <ConfirmDialog
      title={dialog.title}
      text={dialog.text}
      confirmLabel={dialog.confirmLabel}
      confirmDisabled={dialog.action === 'force' && data.guards.length >= 2 && typedName.trim() !== data.name}
      onconfirm={() => perform(dialog.action)}
      oncancel={() => (dialog = null)}
    >
      {#if dialog.action === 'rollback'}
        <label class="f">
          <span>{t('update.rollback_reason_label')}</span>
          <input type="text" bind:value={rollbackReason} maxlength="500" placeholder={t('update.rollback_reason_placeholder')} />
        </label>
      {/if}
      {#if dialog.action === 'skip'}
        <label class="f">
          <span>{t('update.skip_reason_label')}</span>
          <input type="text" bind:value={skipReason} maxlength="500" placeholder={t('update.skip_reason_placeholder')} />
        </label>
      {/if}
      {#if dialog.action === 'force'}
        <p class="note">{t('update.force_guards_heading')}</p>
        <ul class="guard-list">
          {#each data.guards as guard}
            <li>{guardLabel(guard)}{#if guard === 'maturing' && data.maturing_seconds > 0} — {t('update.force_maturing_left', { hours: Math.ceil(data.maturing_seconds / 3600) })}{/if}</li>
          {/each}
        </ul>
        {#if dialog.backup}
          <p class="note">{t('update.force_backup_first')}</p>
        {/if}
        <label class="f">
          <span>{t('update.force_reason_label')}</span>
          <input type="text" bind:value={forceReason} maxlength="500" placeholder={t('update.force_reason_placeholder')} />
        </label>
        {#if data.guards.length >= 2}
          <label class="f">
            <span>{t('update.force_type_name', { name: data.name })}</span>
            <input type="text" bind:value={typedName} autocomplete="off" autocapitalize="off" spellcheck="false" />
          </label>
        {/if}
      {/if}
    </ConfirmDialog>
  {/if}
{/if}
