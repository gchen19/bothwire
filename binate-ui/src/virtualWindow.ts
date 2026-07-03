/**
 * Shared list-windowing math for high-throughput panes.
 *
 * Mirrors the hand-rolled virtualization introduced in HexView: only the rows
 * inside the scroll viewport (plus overscan) are mounted, with top/bottom
 * spacer elements standing in for the unmounted rows so the scrollbar geometry
 * is unchanged. When the viewport height is unknown (0 — before first layout,
 * or under jsdom in tests) both helpers fall back to a full render so behavior
 * is identical to the non-virtualized implementation.
 *
 * The project deliberately uses no virtualization library — these are pure
 * functions so the math is unit-testable in isolation.
 */

export interface WindowSlice {
  /** Index of the first mounted row (inclusive). */
  start: number;
  /** Index one past the last mounted row (exclusive). */
  end: number;
  /** Pixel height of the spacer standing in for rows [0, start). */
  padTop: number;
  /** Pixel height of the spacer standing in for rows [end, total). */
  padBottom: number;
}

/**
 * Windowing for lists where every row has the same fixed pixel height
 * (RouterView traffic rows, and the DecoderPane fast path when no row is
 * expanded).
 */
export function fixedWindow(
  total: number,
  rowHeight: number,
  scrollTop: number,
  viewportH: number,
  overscan: number
): WindowSlice {
  if (viewportH <= 0) {
    return { start: 0, end: total, padTop: 0, padBottom: 0 };
  }
  const start = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const end = Math.min(
    total,
    Math.ceil((scrollTop + viewportH) / rowHeight) + overscan
  );
  return {
    start,
    end,
    padTop: start * rowHeight,
    padBottom: (total - end) * rowHeight,
  };
}

/** Smallest index i such that arr[i] > target (arr ascending). */
function upperBound(arr: number[], target: number): number {
  let lo = 0;
  let hi = arr.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (arr[mid] <= target) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** Smallest index i such that arr[i] >= target (arr ascending). */
function lowerBound(arr: number[], target: number): number {
  let lo = 0;
  let hi = arr.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (arr[mid] < target) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/**
 * Windowing for lists with per-row heights (DecoderPane rows expanded to show
 * parsed fields). Builds a prefix-sum offset table and binary-searches the
 * viewport edges — O(n) per render, which is negligible at the 10k-row cap and
 * only paid while at least one row is expanded (callers use `fixedWindow` as
 * the fast path otherwise).
 */
export function variableWindow(
  heights: number[],
  scrollTop: number,
  viewportH: number,
  overscan: number
): WindowSlice {
  const total = heights.length;
  if (viewportH <= 0) {
    return { start: 0, end: total, padTop: 0, padBottom: 0 };
  }
  // offsets[i] = top edge of row i; offsets[total] = full content height.
  const offsets = new Array<number>(total + 1);
  offsets[0] = 0;
  for (let i = 0; i < total; i++) offsets[i + 1] = offsets[i] + heights[i];

  // First visible row: last row whose top edge is at or above scrollTop.
  const firstVisible = Math.max(0, upperBound(offsets, scrollTop) - 1);
  // One past the last visible row: first row whose top edge is at or below
  // the viewport bottom edge.
  const lastVisible = Math.min(total, lowerBound(offsets, scrollTop + viewportH));

  const start = Math.max(0, firstVisible - overscan);
  const end = Math.min(total, lastVisible + overscan);
  return {
    start,
    end,
    padTop: offsets[start],
    padBottom: offsets[total] - offsets[end],
  };
}
