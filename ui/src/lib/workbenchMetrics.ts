export interface ProgressSample {
  /** Millisecond timestamp, such as Date.now(). */
  at: number;
  rowsAnalyzed: number;
}

export const DEFAULT_PAGE_SIZE = 50;
export const MAX_PAGE_SIZE = 200;

function validSamples(samples: readonly ProgressSample[]): boolean {
  if (!Array.isArray(samples) || samples.length < 2) return false;

  let previousAt: number | null = null;
  for (const sample of samples) {
    if (!sample || typeof sample !== 'object') return false;
    if (
      !Number.isFinite(sample.at) ||
      !Number.isFinite(sample.rowsAnalyzed) ||
      sample.rowsAnalyzed < 0
    ) {
      return false;
    }
    // Strictly increasing timestamps reject duplicates and reversed samples.
    if (previousAt !== null && sample.at <= previousAt) return false;
    previousAt = sample.at;
  }
  return true;
}

/** Return rows per second using the first and last chronological samples. */
export function calculateThroughput(samples: readonly ProgressSample[]): number | null {
  if (!validSamples(samples)) return null;

  const first = samples[0];
  const last = samples[samples.length - 1];
  const elapsedMs = last.at - first.at;
  const analyzedDelta = last.rowsAnalyzed - first.rowsAnalyzed;
  if (!Number.isFinite(elapsedMs) || elapsedMs <= 0) return null;
  if (!Number.isFinite(analyzedDelta) || analyzedDelta < 0) return null;

  const rate = analyzedDelta / (elapsedMs / 1000);
  return Number.isFinite(rate) && rate >= 0 ? rate : null;
}

/** Estimate seconds left at the measured rate, or null when it is not meaningful. */
export function estimateRemainingSeconds(
  samples: readonly ProgressSample[],
  estimatedTotalRows: number,
): number | null {
  if (!Number.isFinite(estimatedTotalRows)) return null;
  const rate = calculateThroughput(samples);
  if (rate === null || rate <= 0) return null;

  const latest = samples[samples.length - 1];
  if (estimatedTotalRows < latest.rowsAnalyzed) return null;
  const seconds = (estimatedTotalRows - latest.rowsAnalyzed) / rate;
  return Number.isFinite(seconds) && seconds >= 0 ? seconds : null;
}

/** Clamp to a positive integer page size, using a safe fallback for invalid input. */
export function clampPageSize(pageSize: unknown, fallback: number = DEFAULT_PAGE_SIZE): number {
  const safeFallback =
    typeof fallback === 'number' && Number.isFinite(fallback) && fallback > 0
      ? fallback
      : DEFAULT_PAGE_SIZE;
  const value = typeof pageSize === 'number' && Number.isFinite(pageSize) ? pageSize : safeFallback;
  return Math.min(MAX_PAGE_SIZE, Math.max(1, Math.floor(value)));
}

/** Convert a 1-based page number to its zero-based row offset. */
export function pageOffset(page: number, pageSize: number): number {
  if (
    !Number.isFinite(page) ||
    !Number.isFinite(pageSize) ||
    page < 1 ||
    pageSize <= 0
  ) {
    return 0;
  }
  const offset = (Math.floor(page) - 1) * clampPageSize(pageSize);
  return Number.isSafeInteger(offset) && offset >= 0 ? offset : 0;
}
