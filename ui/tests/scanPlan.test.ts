import assert from 'node:assert/strict';
import test from 'node:test';
import { planApprovalFailure, scanOptionsEqual } from '../src/lib/scanPlan.ts';
import type { PlanReport, ScanOptions, ScanPlan } from '../src/lib/types.ts';

const options: ScanOptions = {
  mode: 'full',
  tables: ['main.people'],
  batch_size: 5000,
  max_rows: 0,
  sample_rate: 1,
  ai_review: false,
  include_clean: false,
};
const plan = { table_id: 'main.people' } as ScanPlan;
const validReport = (): PlanReport => ({ plans: [plan], errors: [] });

test('a successful current preview can be approved', () => {
  assert.equal(
    planApprovalFailure(validReport(), 'conn', options, 'conn', options),
    null,
  );
});

test('planner errors block approval even when table plans exist', () => {
  const report: PlanReport = { plans: [plan], errors: ['preflight failed'] };
  assert.equal(
    planApprovalFailure(report, 'conn', options, 'conn', options),
    'failed',
  );
});

test('an empty report and a missing report cannot be approved', () => {
  assert.equal(
    planApprovalFailure({ plans: [], errors: [] }, 'conn', options, 'conn', options),
    'empty',
  );
  assert.equal(planApprovalFailure(null, 'conn', options, 'conn', options), 'missing');
});

test('changed connection or options make a preview stale', () => {
  assert.equal(
    planApprovalFailure(validReport(), 'other', options, 'conn', options),
    'stale',
  );
  assert.equal(
    planApprovalFailure(
      validReport(),
      'conn',
      { ...options, sample_rate: 0.5 },
      'conn',
      options,
    ),
    'stale',
  );
});

test('target order does not invalidate an otherwise identical preview', () => {
  const reordered = { ...options, tables: ['main.audit_logs', 'main.people'] };
  const original = { ...options, tables: ['main.people', 'main.audit_logs'] };
  assert.equal(scanOptionsEqual(original, reordered), true);
  assert.equal(scanOptionsEqual(original, { ...reordered, batch_size: 1 }), false);
});
