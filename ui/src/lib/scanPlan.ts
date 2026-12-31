import type { PlanReport, ScanOptions } from './types';

export type PlanApprovalFailure = 'missing' | 'failed' | 'empty' | 'stale';

/** Compare the complete run configuration, treating target order as irrelevant. */
export function scanOptionsEqual(a: ScanOptions, b: ScanOptions): boolean {
  return (
    a.mode === b.mode &&
    a.batch_size === b.batch_size &&
    a.max_rows === b.max_rows &&
    a.sample_rate === b.sample_rate &&
    a.ai_review === b.ai_review &&
    a.include_clean === b.include_clean &&
    [...a.tables].sort().join('\u0000') === [...b.tables].sort().join('\u0000')
  );
}

/**
 * A report is approval-ready only when planning succeeded and produced at
 * least one table plan. Any planner error makes the whole preview unsafe to
 * approve, even if some table plans were returned.
 */
export function planApprovalFailure(
  report: PlanReport | null,
  connectionId: string,
  options: ScanOptions,
  plannedConnectionId: string | null,
  plannedOptions: ScanOptions | null,
): PlanApprovalFailure | null {
  if (!report || plannedConnectionId === null || plannedOptions === null) return 'missing';
  if (report.errors.length > 0) return 'failed';
  if (report.plans.length === 0) return 'empty';
  if (connectionId !== plannedConnectionId || !scanOptionsEqual(options, plannedOptions)) {
    return 'stale';
  }
  return null;
}
