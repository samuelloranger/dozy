// Labels for the decisions audit trail. The server stores stable codes; the
// page translates the ones it knows and shows anything else as written, so a
// future action (force/skip/snooze/pin) still reads sensibly before its
// translation lands.
import { t } from './i18n.svelte.js';

const ACTIONS = [
  'apply',
  'apply_failed',
  'wait',
  'hold',
  'release',
  'rollback',
  'rollback_failed',
  'bump',
  'restart',
  'restart_failed',
  'deploy',
  'self_update',
  'settings_change',
  'force',
  'skip',
  'snooze',
  'pin',
];

const ACTORS = ['human', 'auto', 'brain', 'system', 'cli', 'webhook'];

const REASONS = [
  'asked by the owner',
  'applied from hold',
  'auto lane',
  'approval required',
  'major version',
  'breaking changes',
  'no fresh backup',
  'no summary',
  'maturing',
  'found on request',
  'force apply',
  'restart loop',
  'healthcheck unhealthy',
  'out of memory',
  'exited on its own',
  'probe failing',
  'never started',
  'interrupted',
  'backup failed',
  'changed since',
  'excluded',
  'not waiting',
  'shutting down',
  'deployed',
  'no change',
  'the service did not come up with the new image',
];

const GUARDS = [...REASONS, 'stateful service', 'excluded lane'];

export function actionLabel(action) {
  return ACTIONS.includes(action) ? t(`decisions.action.${action}`) : (action ?? '');
}

export function actorLabel(decision) {
  const base = ACTORS.includes(decision.actor) ? t(`decisions.actor.${decision.actor}`) : (decision.actor ?? '');
  return decision.actor_name ? `${base} (${decision.actor_name})` : base;
}

export function reasonLabel(reason) {
  if (!reason) return '';
  // Codes that carry a parameter.
  if (reason.startsWith('tag ')) return t('decisions.reason.tag', { tag: reason.slice(4) });
  if (reason.startsWith('failed: ')) return t('decisions.reason.failed', { detail: reason.slice(8) });
  return REASONS.includes(reason) ? t(`decisions.reason.${reason}`) : reason;
}

export function guardLabel(guard) {
  return GUARDS.includes(guard) ? t(`decisions.guard.${guard}`) : guard;
}

export const ACTION_FILTERS = ['', ...ACTIONS.filter((action) => !['skip', 'snooze', 'pin'].includes(action))];
