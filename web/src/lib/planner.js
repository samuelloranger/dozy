// Smart planner labels (#18). The server stores stable reason codes; the
// page translates the ones it knows and shows the rest as written.
import { t } from './i18n.svelte.js';
import { EXCLUSION_REASONS } from './planner-codes.js';


export function exclusionLabel(reason) {
  return EXCLUSION_REASONS.includes(reason) ? t(`planner.reason.${reason}`) : reason;
}

export function windowSourceLabel(window) {
  if (!window) return '';
  if (window.source === 'configured') return t('planner.window_configured');
  if (window.source === 'history')
    return t('planner.window_history', { applies: window.applies, snoozes: window.snoozes });
  return t('planner.window_default');
}
