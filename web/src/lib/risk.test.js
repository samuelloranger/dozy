import { describe, expect, test } from 'bun:test';
import { RISK_LEVELS, RISK_REASONS, riskPillClass, riskRelevant } from './risk-codes.js';
import viewsEn from './locales/views.en.json';
import viewsFr from './locales/views.fr.json';
import appEn from './locales/app.en.json';
import appFr from './locales/app.fr.json';

describe('notes risk badges', () => {
  test('high, medium and unknown are relevant; low stays quiet in tables', () => {
    expect(riskRelevant({ level: 'high', score: 85 })).toBe(true);
    expect(riskRelevant({ level: 'medium', score: 50 })).toBe(true);
    expect(riskRelevant({ level: 'unknown', score: null })).toBe(true);
    expect(riskRelevant({ level: 'low', score: 10 })).toBe(false);
    expect(riskRelevant(null)).toBe(false);
  });

  test('pill classes escalate with the level', () => {
    expect(riskPillClass('high')).toBe('pill neg');
    expect(riskPillClass('medium')).toBe('pill warn');
    expect(riskPillClass('unknown')).toBe('pill warn');
    expect(riskPillClass('low')).toBe('pill pos');
  });

  test('every level and reason code is translated in en and fr', () => {
    for (const level of RISK_LEVELS) {
      expect(viewsEn[`risk.level.${level}`], level).toBeTruthy();
      expect(viewsFr[`risk.level.${level}`], level).toBeTruthy();
    }
    for (const code of RISK_REASONS) {
      expect(viewsEn[`risk.reason.${code}`], code).toBeTruthy();
      expect(viewsFr[`risk.reason.${code}`], code).toBeTruthy();
    }
    for (const dict of [appEn, appFr]) {
      expect(dict['settings.updates.riskThreshold']).toBeTruthy();
      expect(dict['settings.updates.unknownRisk.stateful']).toBeTruthy();
    }
    for (const dict of [viewsEn, viewsFr]) {
      expect(dict['decisions.reason.risk score']).toBeTruthy();
      expect(dict['decisions.guard.unknown risk']).toBeTruthy();
    }
  });
});
