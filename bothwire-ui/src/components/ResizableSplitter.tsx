import { useRef, useState, useCallback, useEffect, ReactNode } from "react";
import "./ResizableSplitter.css";

/** How far one arrow-key press moves the divider, in px. */
const KEY_STEP = 16;
/** Shift+arrow, for crossing a pane quickly without holding a key down. */
const KEY_STEP_LARGE = 96;

export interface ResizableSplitterProps {
  /** Direction of the split: horizontal = left|right, vertical = top|bottom */
  direction?: "horizontal" | "vertical";
  /** Minimum size (px) of the first pane */
  minFirstPane?: number;
  /** Minimum size (px) of the second pane */
  minSecondPane?: number;
  /** Initial size (px) of the first pane. If omitted, uses 50%. */
  defaultFirstPaneSize?: number;
  /**
   * Current size (px) of the first pane, when the caller owns it — pass this
   * with `onResize` to persist the position. Left undefined, the component
   * keeps the size internally and it is lost on remount.
   */
  firstPaneSize?: number | null;
  /**
   * Called with the new first-pane size whenever the user moves the divider,
   * by drag or by keyboard. The caller decides whether and how to persist;
   * `App` routes these through `persistSettingsDebounced` per the settings rule
   * in CLAUDE.md.
   */
  onResize?: (size: number) => void;
  /** Accessible name for the divider, e.g. "Terminal and panels". */
  label?: string;
  /**
   * Which pane carries the explicit size; the other flexes.
   *
   * Defaults to the first. The script panel wants `"second"`: a user drags "how
   * tall is the script panel", and sizing the first pane instead would pin the
   * *terminal* height and make the script panel absorb every window resize —
   * the opposite of the behaviour it had before (gh #238).
   */
  sizedPane?: "first" | "second";
  /**
   * `data-testid` for the divider. Several splitters can be on screen at once,
   * so a caller-supplied name beats scoping by ancestor in a selector. Defaults
   * to `splitter-handle`, which is what existing tests and specs use.
   */
  handleTestId?: string;
  /**
   * Render only the first pane — no divider, no second pane box.
   *
   * Lets a caller keep this component mounted when the split is not in use, so
   * the first pane's DOM node never moves. `App` needs that: xterm binds to the
   * terminal div in an effect with `[]` deps, so if React ever recreates that
   * node the terminal is silently orphaned (gh #238).
   */
  collapsed?: boolean;
  /** Two children: first pane and second pane */
  children: [ReactNode, ReactNode];
}

/**
 * A two-pane split with a draggable divider.
 *
 * Keyboard-operable and pointer-based rather than mouse-only (gh #238). Every
 * pane boundary in the app funnels through here, so the accessibility lives in
 * one place: the divider is a real `role="separator"` with `aria-valuenow`, it
 * takes focus, and arrow keys move it. Before this, no splitter in the app
 * could be touched without a mouse.
 *
 * Size is either **controlled** (`firstPaneSize` + `onResize`, so the caller can
 * persist it) or internal (the old behaviour, lost on remount).
 */
export default function ResizableSplitter({
  direction = "horizontal",
  minFirstPane = 100,
  minSecondPane = 100,
  defaultFirstPaneSize,
  firstPaneSize,
  onResize,
  label,
  sizedPane = "first",
  handleTestId = "splitter-handle",
  collapsed = false,
  children,
}: ResizableSplitterProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [internalSize, setInternalSize] = useState<number | null>(
    defaultFirstPaneSize ?? null,
  );
  const [dragging, setDragging] = useState(false);

  const isHorizontal = direction === "horizontal";
  const controlled = firstPaneSize !== undefined;
  const size = controlled ? firstPaneSize : internalSize;

  /** Clamp to the pane minimums, using the container's live geometry. */
  const clamp = useCallback(
    (raw: number) => {
      const container = containerRef.current;
      if (!container) return raw;
      const rect = container.getBoundingClientRect();
      const total = isHorizontal ? rect.width : rect.height;
      // `raw` is always measured from the container's start. When the second
      // pane is the sized one, its size is what's left on the other side.
      const value = sizedPane === "first" ? raw : total - raw - 4;
      const [minSelf, minOther] =
        sizedPane === "first"
          ? [minFirstPane, minSecondPane]
          : [minSecondPane, minFirstPane];
      const maxSelf = total - minOther - 4; // 4px for the handle
      return Math.max(minSelf, Math.min(value, maxSelf));
    },
    [isHorizontal, minFirstPane, minSecondPane, sizedPane],
  );

  const apply = useCallback(
    (raw: number) => {
      const next = clamp(raw);
      if (!controlled) setInternalSize(next);
      onResize?.(next);
    },
    [clamp, controlled, onResize],
  );

  // Pointer events rather than mouse events, so touch and pen work (gh #238).
  const handlePointerDown = useCallback((e: React.PointerEvent) => {
    e.preventDefault();
    setDragging(true);
  }, []);

  useEffect(() => {
    if (!dragging) return;

    const onMove = (e: PointerEvent) => {
      const container = containerRef.current;
      if (!container) return;
      const rect = container.getBoundingClientRect();
      apply(isHorizontal ? e.clientX - rect.left : e.clientY - rect.top);
    };
    const onUp = () => setDragging(false);

    document.addEventListener("pointermove", onMove);
    document.addEventListener("pointerup", onUp);
    // A drag that ends outside the window (or is stolen by the OS) must not
    // leave the divider stuck to the pointer.
    document.addEventListener("pointercancel", onUp);
    return () => {
      document.removeEventListener("pointermove", onMove);
      document.removeEventListener("pointerup", onUp);
      document.removeEventListener("pointercancel", onUp);
    };
  }, [dragging, isHorizontal, apply]);

  /**
   * The divider's current position measured from the container's start — the
   * coordinate space `apply` works in, whichever pane is the sized one.
   */
  const currentStartCoord = useCallback(() => {
    const container = containerRef.current;
    const rect = container?.getBoundingClientRect();
    const total = rect ? (isHorizontal ? rect.width : rect.height) : 0;
    if (size == null) return total > 0 ? total / 2 : minFirstPane;
    return sizedPane === "first" ? size : total - size - 4;
  }, [size, isHorizontal, minFirstPane, sizedPane]);

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const back = isHorizontal ? "ArrowLeft" : "ArrowUp";
      const fwd = isHorizontal ? "ArrowRight" : "ArrowDown";
      const step = e.shiftKey ? KEY_STEP_LARGE : KEY_STEP;

      // An arrow moves the *divider* in the arrow's direction — Down means the
      // divider goes down, so the top pane grows and the bottom shrinks. That
      // is what a user expects from a handle, and it stays true whichever pane
      // carries the explicit size, because `apply` works in container-start
      // coordinates and converts. An earlier draft flipped the step for
      // `sizedPane="second"` and inverted the controls; the test caught it.
      if (e.key === back) {
        e.preventDefault();
        apply(currentStartCoord() - step);
      } else if (e.key === fwd) {
        e.preventDefault();
        apply(currentStartCoord() + step);
      } else if (e.key === "Home") {
        // `clamp` turns these into the real extremes; -Infinity/Infinity would
        // produce NaN through the arithmetic above.
        e.preventDefault();
        apply(0);
      } else if (e.key === "End") {
        e.preventDefault();
        const container = containerRef.current;
        const rect = container?.getBoundingClientRect();
        apply(rect ? (isHorizontal ? rect.width : rect.height) : minFirstPane);
      }
    },
    [apply, currentStartCoord, isHorizontal, minFirstPane, sizedPane],
  );

  const sizedStyle: React.CSSProperties =
    size != null
      ? { flexBasis: size, flexGrow: 0, flexShrink: 0 }
      : { flex: 1 };
  const firstStyle = sizedPane === "first" ? sizedStyle : { flex: 1 };
  const secondStyle = sizedPane === "second" ? sizedStyle : { flex: 1 };

  // `aria-valuenow` needs a number even before the container has been measured;
  // a screen reader announcing "50" for an even split is right, and better than
  // announcing nothing.
  const rect = containerRef.current?.getBoundingClientRect();
  const total = rect ? (isHorizontal ? rect.width : rect.height) : 0;
  const valueNow =
    total > 0 && size != null ? Math.round((size / total) * 100) : 50;

  return (
    <div
      ref={containerRef}
      className={`resizable-splitter resizable-splitter--${direction}`}
      data-testid="resizable-splitter"
    >
      <div
        className="resizable-splitter__pane"
        style={collapsed ? { flex: 1 } : firstStyle}
        data-testid="splitter-pane-first"
      >
        {children[0]}
      </div>
      {collapsed ? null : (
      <div
        className={`resizable-splitter__handle ${dragging ? "resizable-splitter__handle--dragging" : ""}`}
        onPointerDown={handlePointerDown}
        onKeyDown={handleKeyDown}
        role="separator"
        tabIndex={0}
        aria-orientation={isHorizontal ? "vertical" : "horizontal"}
        aria-valuenow={valueNow}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-label={label}
        data-testid={handleTestId}
      />
      )}
      {collapsed ? null : (
        <div className="resizable-splitter__pane" style={secondStyle} data-testid="splitter-pane-second">
          {children[1]}
        </div>
      )}
    </div>
  );
}
