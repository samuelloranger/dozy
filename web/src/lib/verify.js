// Post-update verification labels (#19). The server stores stable codes;
// the page translates the ones it knows and shows the rest as written.
import { t } from './i18n.svelte.js';

export const VERDICTS = ['healthy', 'degraded', 'failed'];

const REASONS = [
  'verified',
  'restarted',
  'healthcheck starting',
  'probe not answering',
  'log errors',
  'not running',
  'stopped',
  'restart loop',
  'healthcheck unhealthy',
  'out of memory',
  'exited on its own',
  'probe failing',
  'never started',
  'apply failed',
  'interrupted',
  'one-shot job finished',
];

export function verdictLabel(verdict) {
  return VERDICTS.includes(verdict) ? t(`verify.verdict.${verdict}`) : (verdict ?? '');
}

export function verdictPillClass(verdict) {
  if (verdict === 'healthy') return 'pill pos';
  if (verdict === 'degraded') return 'pill warn';
  if (verdict === 'failed') return 'pill neg';
  return 'pill';
}

export function verifyReasonLabel(reason) {
  if (!reason) return '';
  return REASONS.includes(reason) ? t(`verify.reason.${reason}`) : reason;
}

/** One evidence code (`restarts:2`, `logs:errors:12`) as a readable line. */
export function evidenceLabel(code) {
  const [kind, ...rest] = String(code).split(':');
  const value = rest.join(':');
  switch (kind) {
    case 'state':
      return t('verify.evidence.state', { value });
    case 'health':
      return t('verify.evidence.health', { value });
    case 'restarts':
      return t('verify.evidence.restarts', { count: value });
    case 'oom':
      return t('verify.evidence.oom');
    case 'probe':
      if (value === 'none') return t('verify.evidence.probe_none');
      return t(`verify.evidence.probe_${rest[0]}`, { count: rest[1] ?? '0' });
    case 'logs':
      if (value === 'unchecked') return t('verify.evidence.logs_unchecked');
      return t('verify.evidence.logs_errors', { count: rest[1] ?? '0' });
    case 'proof':
      return t(`verify.evidence.proof_${value}`);
    default:
      return code;
  }
}
