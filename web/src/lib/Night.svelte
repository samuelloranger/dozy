<script>
  import { clock, when } from './format.js';
  import Link from './Link.svelte';
  import { t } from './i18n.svelte.js';

  let { night } = $props();

  const low = $derived(night.now - 26 * 3600);
  const high = $derived(night.now + 22 * 3600);
  const windowSec = $derived(night.checkpoints?.at(-1) ?? 86400);
  const checkpoints = $derived(night.checkpoints ?? []);
  const rows = $derived(
    (night.rows ?? []).map((row) => {
      const end = row.applied_at + windowSec;
      const until = Math.min(row.decided_at ?? night.now, end, night.now);
      return { ...row, end, until };
    }),
  );

  function x(at) {
    const clamped = Math.min(Math.max(at, low), high);
    return ((clamped - low) / (high - low)) * 100;
  }

  function span(a, b) {
    const left = x(a);
    const width = Math.max(x(b) - left, 0.6);
    return `left:${left.toFixed(2)}%;width:${width.toFixed(2)}%`;
  }

  function pos(at) {
    return `left:${x(at).toFixed(2)}%`;
  }
</script>

<section class="card night">
  <header>
    <h2>{t('common.night.title')}</h2>
    <span>{t('common.night.subtitle')}</span>
  </header>
  {#if rows.length === 0}
    <div class="empty">
      <b>{t('common.night.emptyTitle')}</b>
      {t('common.night.emptyBody')}
    </div>
  {/if}
  {#each rows as row (row.id)}
    <Link
      href={`/update/${row.id}`}
      class="row"
      title={t('common.night.rowTitle', { name: row.name, time: when(row.applied_at) })}
    >
      <span class="nm">{row.name}</span>
      <span class="track">
        <i class="bar" style={span(row.applied_at, row.until)}></i>
        {#if row.status === 'watching' && row.end > night.now}
          <i class="bar future" style={span(night.now, row.end)}></i>
        {/if}
        {#each checkpoints.slice(0, -1) as offset}
          {#if row.applied_at + offset <= row.until}
            <i class="tick" style={pos(row.applied_at + offset)}></i>
          {/if}
        {/each}
        {#if row.status === 'ok'}
          <i class="end pos" style={pos(row.end)}></i>
        {:else if row.status === 'untested' || row.status === 'stopped'}
          <i class="end neu" style={pos(Math.min(row.end, night.now))}></i>
        {:else if row.status === 'failed'}
          <i class="end neg" style={pos(row.until)}></i>
        {:else if row.status === 'watching'}
          <i class="end open" style={pos(row.end)}></i>
        {/if}
        <i class="nowline" style={pos(night.now)}></i>
      </span>
    </Link>
  {/each}
  {#if rows.length > 0}
    <div class="axis" aria-hidden="true">
      <span></span>
      <span class="track">
        <span style={pos(night.now - 18 * 3600)}>{clock(night.now - 18 * 3600)}</span>
        <span style={pos(night.now)}>{t('common.night.now')}</span>
        <span style={pos(night.now + 16 * 3600)}>{clock(night.now + 16 * 3600)}</span>
      </span>
    </div>
    <div class="legend">
      <span><b></b>{t('common.night.legend.watched')}</span>
      <span><b class="f"></b>{t('common.night.legend.remaining')}</span>
      <span><b class="d"></b>{t('format.pill.ok')}</span>
      <span><b class="n"></b>{t('common.night.legend.untested')}</span>
      <span><b class="x"></b>{t('format.pill.failed')}</span>
    </div>
  {/if}
</section>
