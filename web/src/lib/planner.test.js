import { describe, expect, test } from 'bun:test';
import appEn from './locales/app.en.json';
import appFr from './locales/app.fr.json';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';
import { EXCLUSION_REASONS } from './planner-codes.js';

const en = { ...appEn, ...viewsEn };
const fr = { ...appFr, ...viewsFr };

describe('planner labels', () => {
  test('every exclusion reason is translated in both locales', () => {
    for (const reason of EXCLUSION_REASONS) {
      expect(en[`planner.reason.${reason}`], reason).toBeTruthy();
      expect(fr[`planner.reason.${reason}`], reason).toBeTruthy();
    }
  });
  test('home planner and settings strings exist in both locales', () => {
    for (const key of [
      'planner.heading',
      'planner.note',
      'planner.apply_now',
      'planner.schedule',
      'planner.cancel_scheduled',
      'planner.scheduled_for',
      'planner.excluded_heading',
      'planner.outcome_failed',
      'planner.running',
      'planner.outcome_applied',
      'planner.outcome_dropped',
      'planner.outcome_expired',
      'planner.dismiss',
      'planner.dialog_dismiss_title',
      'planner.dialog_dismiss_text',
      'planner.toast_started',
      'planner.toast_failed',
      'planner.toast_dropped',
      'planner.toast_expired',
      'settings.planner.title',
      'settings.planner.enabled',
      'settings.planner.maxBatch',
      'settings.planner.window',
      'decisions.action.plan',
      'decisions.reason.approved batch',
      'decisions.reason.batch approved for window',
      'decisions.reason.batch window expired',
    ]) {
      expect(en[key], key).toBeTruthy();
      expect(fr[key], key).toBeTruthy();
    }
  });
});
