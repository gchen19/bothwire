import { useEffect, useState } from "react";

/**
 * True while the window is narrower than `breakpoint` px (gh #202).
 *
 * Backed by `matchMedia` rather than a `resize` listener so the component
 * re-renders only when the threshold is actually crossed, not on every pixel of
 * a drag. Returns `false` in environments without `matchMedia` (jsdom without
 * the shim, SSR) so the pane simply behaves as it did before.
 */
export default function useViewportNarrow(breakpoint: number): boolean {
  const query = `(max-width: ${breakpoint - 1}px)`;

  const [narrow, setNarrow] = useState(() => {
    if (typeof window === "undefined" || !window.matchMedia) return false;
    return window.matchMedia(query).matches;
  });

  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia(query);
    // Re-read on subscribe: the breakpoint may have changed, or the window may
    // have been resized between the initial render and this effect.
    setNarrow(mq.matches);
    const onChange = (e: MediaQueryListEvent) => setNarrow(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [query]);

  return narrow;
}
