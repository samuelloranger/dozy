import { describe, expect, test } from 'bun:test';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';
import appEn from './locales/app.en.json';
import appFr from './locales/app.fr.json';

const en = { ...appEn, ...viewsEn };
const fr = { ...appFr, ...viewsFr };

describe('verification labels', () => {
  test('every verdict and reason code is translated in en and fr', () => {
    for (const verdict of ['healthy', 'degraded', 'failed']) {
      expect(en[`verify.verdict.${verdict}`], verdict).toBeTruthy();
      expect(fr[`verify.verdict.${verdict}`], verdict).toBeTruthy();
    }
    for (const reason of [
      'verified', 'restarted', 'healthcheck starting', 'probe not answering', 'log errors',
      'not running', 'stopped', 'restart loop', 'healthcheck unhealthy', 'out of memory',
      'exited on its own', 'probe failing', 'never started', 'apply failed', 'interrupted',
      'one-shot job finished',
    ]) {
      expect(en[`verify.reason.${reason}`], reason).toBeTruthy();
      expect(fr[`verify.reason.${reason}`], reason).toBeTruthy();
    }
  });

  test('evidence, home rollback and settings verification strings exist in both locales', () => {
    for (const key of [
      'verify.evidence.state', 'verify.evidence.health', 'verify.evidence.restarts',
      'verify.evidence.oom', 'verify.evidence.probe_none', 'verify.evidence.probe_successes',
      'verify.evidence.probe_failures', 'verify.evidence.logs_unchecked',
      'verify.evidence.logs_errors', 'verify.evidence.proof_healthcheck',
      'verify.evidence.proof_probe', 'verify.evidence.proof_none',
      'verify.recommended', 'verify.verified', 'home.rollback', 'home.rollback_recommended',
      'update.verification_heading', 'update.rollback_reason_label',
      'settings.verification.title', 'settings.verification.window',
      'settings.verification.services', 'decisions.action.verification',
    ]) {
      expect(en[key], key).toBeTruthy();
      expect(fr[key], key).toBeTruthy();
    }
  });
});
