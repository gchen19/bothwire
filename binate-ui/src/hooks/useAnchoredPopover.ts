import { useLayoutEffect } from "react";

/** Space between the anchor and the popover, in px. */
const GAP = 4;
/** Least distance from any window edge, in px. */
const MARGIN = 8;

/**
 * Place an open popover against its anchor, in window coordinates (gh #359).
 *
 * The popover's CSS must be `position: fixed`. Toolbars and panes clip
 * (`overflow: hidden`), and an absolutely positioned popover inside one is cut
 * off with it: present in the DOM and impossible to click. Fixed positioning
 * escapes the clipping while the element stays where it is in the document, so
 * Tab order, focus and `contains()` checks work as they read.
 *
 * It opens below the anchor, or above when there is more room there, stays
 * inside the window, and scrolls if neither side fits it.
 */
export default function useAnchoredPopover(
  open: boolean,
  anchorRef: React.RefObject<HTMLElement | null>,
  popoverRef: React.RefObject<HTMLElement | null>,
  /** Which edge lines up with the anchor's. */
  align: "start" | "end" = "start",
) {
  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const popover = popoverRef.current;
    if (!open || !anchor || !popover) return;

    const place = () => {
      const a = anchor.getBoundingClientRect();
      const width = popover.offsetWidth;
      // Its full height, even while `maxHeight` below is holding it shorter.
      const height = popover.scrollHeight + popover.offsetHeight - popover.clientHeight;
      const below = window.innerHeight - a.bottom - GAP - MARGIN;
      const above = a.top - GAP - MARGIN;
      const goesBelow = height <= below || below >= above;
      const shown = Math.min(height, goesBelow ? below : above);
      const left = align === "end" ? a.right - width : a.left;
      const maxLeft = window.innerWidth - width - MARGIN;
      popover.style.left = `${Math.max(MARGIN, Math.min(left, maxLeft))}px`;
      popover.style.top = `${goesBelow ? a.bottom + GAP : a.top - GAP - shown}px`;
      popover.style.maxHeight = `${goesBelow ? below : above}px`;
    };
    place();

    // The popover's content can load late, and anything around the anchor can
    // change size and move it: a toolbar shedding controls, a resized window.
    const observer = new ResizeObserver(place);
    observer.observe(popover);
    for (let el: HTMLElement | null = anchor; el; el = el.parentElement) observer.observe(el);
    document.addEventListener("scroll", place, true);
    return () => {
      observer.disconnect();
      document.removeEventListener("scroll", place, true);
    };
  }, [open, anchorRef, popoverRef, align]);
}
