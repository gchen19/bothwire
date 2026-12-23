import { useCallback, useEffect, useState } from "react";

/**
 * Observe an element's content width. Returns a **callback ref** to attach and
 * the width in px, or `null` while it has none.
 *
 * For layout that has to react to how much room a *container* actually got,
 * rather than to the window (gh #239). The toolbar's room is the window minus
 * the sessions pane, and that pane is user-resizable between 160 and 400px — so
 * a window-width breakpoint is off by up to 240px depending on a setting, and
 * picks the wrong moment to shed a control for anyone who has dragged it.
 *
 * A callback ref rather than a `RefObject` because the element it measures is
 * conditionally rendered: the toolbar appears only once a session exists, which
 * is an event later than mount. An effect keyed on a ref object runs once, when
 * `ref.current` is still null, and never again — the first version of this hook
 * did exactly that and reported `null` forever.
 *
 * Safe against a feedback loop only because the observed element's width does
 * not depend on its contents: `.toolbar` is a `nowrap` flex row inside a column
 * the parent sizes, so what it contains cannot change how wide it is.
 *
 * A zero width means "not laid out yet" and is reported as `null`, not as an
 * extremely narrow element. jsdom always measures zero, so a consumer treating
 * `null` as "no constraint" behaves in unit tests exactly as it does before
 * first paint in a real window.
 */
export default function useElementWidth(): {
  ref: (el: HTMLElement | null) => void;
  width: number | null;
} {
  const [el, setEl] = useState<HTMLElement | null>(null);
  const [width, setWidth] = useState<number | null>(null);
  const ref = useCallback((next: HTMLElement | null) => setEl(next), []);

  useEffect(() => {
    if (!el || typeof ResizeObserver === "undefined") {
      setWidth(null);
      return;
    }
    const read = (next: number) => setWidth(next > 0 ? Math.round(next) : null);
    read(el.clientWidth);

    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        read(entry.contentRect?.width ?? (entry.target as HTMLElement).clientWidth);
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [el]);

  return { ref, width };
}
