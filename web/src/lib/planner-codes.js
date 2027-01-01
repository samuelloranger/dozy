// Planner exclusion codes (#18), kept apart from the labels so tests can
// read them without the Svelte runtime.
export const EXCLUSION_REASONS = [
  'excluded lane',
  'pinned',
  'snoozed',
  'held',
  'not waiting',
  'scheduled',
  'not running',
  'dependencies unknown',
  'major version',
  'high risk',
  'unknown risk',
  'stateful service',
  'no fresh backup',
  'breaking changes',
  'maturing',
  'no summary',
  'dependency excluded',
  'dependency cycle',
  'batch full',
  'planner off',
];
