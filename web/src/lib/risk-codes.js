// Stable risk codes shared with the server (#17), without the translator so
// they can be unit-tested outside Svelte.
export const RISK_LEVELS = ['low', 'medium', 'high', 'unknown'];

export const RISK_REASONS = [
  'breaking',
  'db_migration',
  'removed',
  'config_change',
  'new_permissions',
  'deprecated',
  'security_fix',
  'feature',
  'bugfix',
  'bugfix_only',
  'patch_release',
  'unclassified_notes',
  'no_notes',
  'notes_unavailable',
  'not_analyzed',
  'rebuild',
  'ai_high_risk',
  'ai_breaking_quote',
  'ai_low_risk',
];

/** Pill class per level: high is negative, medium/unknown warn, low is calm. */
export function riskPillClass(level) {
  if (level === 'high') return 'pill neg';
  if (level === 'medium' || level === 'unknown') return 'pill warn';
  return 'pill pos';
}

/** Worth a badge in a table or the attention list. Low stays quiet there;
 * the detail page always explains the full assessment. */
export function riskRelevant(risk) {
  return Boolean(risk && ['high', 'medium', 'unknown'].includes(risk.level));
}
