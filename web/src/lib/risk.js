// Labels for the deterministic notes risk (#17). The server stores stable
// codes; unknown codes are shown as written rather than hidden.
import { t } from './i18n.svelte.js';
import { RISK_LEVELS, RISK_REASONS } from './risk-codes.js';

export { riskPillClass, riskRelevant } from './risk-codes.js';

export function riskLevelLabel(level) {
  return RISK_LEVELS.includes(level) ? t(`risk.level.${level}`) : (level ?? '');
}

export function riskReasonLabel(code) {
  return RISK_REASONS.includes(code) ? t(`risk.reason.${code}`) : (code ?? '');
}

/** "high risk · 85/100", or just "risk unknown" when there is no score. */
export function riskBadgeText(risk) {
  if (!risk) return '';
  if (risk.score === null || risk.score === undefined) return riskLevelLabel(risk.level);
  return t('risk.badge', { level: riskLevelLabel(risk.level), score: risk.score });
}
