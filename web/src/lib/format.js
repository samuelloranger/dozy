import { localeTag, t } from './i18n.svelte.js';

export function when(at) {
  if (!at) return '';
  const date = new Date(at * 1000);
  const now = new Date();
  const hm = `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
  const days = Math.round((dayNumber(date) - dayNumber(now)));
  if (days === 0) return hm;
  if (days === -1) return t('format.when.yesterday', { time: hm });
  if (days === 1) return t('format.when.tomorrow', { time: hm });
  const options =
    Math.abs(days) < 7
      ? { weekday: 'long' }
      : { month: 'short', day: 'numeric', year: date.getFullYear() === now.getFullYear() ? undefined : 'numeric' };
  return `${new Intl.DateTimeFormat(localeTag(), options).format(date)} ${hm}`;
}

export function clock(at) {
  if (!at) return '';
  const date = new Date(at * 1000);
  return `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
}

function dayNumber(date) {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86400000;
}

export function word(code) {
  const codes = [
    'running',
    'exited',
    'restarting',
    'created',
    'paused',
    'dead',
    'healthy',
    'unhealthy',
    'starting',
    'none',
    'low',
    'medium',
    'high',
    'unknown',
  ];
  return codes.includes(code) ? t(`format.word.${code}`) : (code ?? '');
}

export function pill(status) {
  const known = {
    ok: ['pill pos', 'format.pill.ok'],
    untested: ['pill', 'format.pill.untested'],
    watching: ['pill', 'format.pill.watching'],
    failed: ['pill neg', 'format.pill.failed'],
    stopped: ['pill', 'format.pill.stopped'],
    superseded: ['pill', 'format.pill.superseded'],
    pending: ['pill warn', 'format.pill.pending'],
    held: ['pill', 'format.pill.held'],
    snoozed: ['pill', 'format.pill.snoozed'],
    skipped: ['pill', 'format.pill.skipped'],
    applying: ['pill', 'format.pill.applying'],
    rolled_back: ['pill neg', 'format.pill.rolledBack'],
    done: ['pill', 'format.pill.done'],
    scheduled: ['pill', 'format.pill.scheduled'],
  };
  const info = known[status];
  return info ? [info[0], t(info[1])] : ['pill', status ?? ''];
}

export function deployOutcome(outcome) {
  if (outcome === 'ok') return ['pill pos', t('format.deploy.ok')];
  if (outcome === 'unchanged') return ['pill warn', t('format.deploy.unchanged')];
  if (outcome === 'failed') return ['pill neg', t('format.pill.failed')];
  return ['pill', t('format.pill.applying')];
}

/** `projet/service` when the names differ, the shared name otherwise. */
export function nameOf(key) {
  const slash = key.indexOf('/');
  if (slash < 0) return key;
  const project = key.slice(0, slash);
  const service = key.slice(slash + 1);
  return project === service ? project : key;
}
