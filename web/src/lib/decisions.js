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
  'bump',
  'restart',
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
  return REASONS.includes(reason) ? t(`decisions.reason.${reason}`) : reason;
}

export function guardLabel(guard) {
  return GUARDS.includes(guard) ? t(`decisions.guard.${guard}`) : guard;
}

export const ACTION_FILTERS = ['', 'apply', 'force', 'wait', 'hold', 'rollback', 'deploy', 'settings_change'];
