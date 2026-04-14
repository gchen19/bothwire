import { useRef, useState, useCallback, useEffect, ReactNode } from "react";
import "./ResizableSplitter.css";

interface ResizableSplitterProps {
  /** Direction of the split: horizontal = left|right, vertical = top|bottom */
  direction?: "horizontal" | "vertical";
  /** Minimum size (px) of the first pane */
  minFirstPane?: number;
  /** Minimum size (px) of the second pane */
  minSecondPane?: number;
  /** Initial size (px) of the first pane. If omitted, uses 50%. */
  defaultFirstPaneSize?: number;
  /** Two children: first pane and second pane */
  children: [ReactNode, ReactNode];
}

export default function ResizableSplitter({
  direction = "horizontal",
  minFirstPane = 100,
  minSecondPane = 100,
  defaultFirstPaneSize,
  children,
}: ResizableSplitterProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [firstPaneSize, setFirstPaneSize] = useState<number | null>(
    defaultFirstPaneSize ?? null
  );
  const [dragging, setDragging] = useState(false);

  const isHorizontal = direction === "horizontal";

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      setDragging(true);
    },
    []
  );

  useEffect(() => {
    if (!dragging) return;

    const handleMouseMove = (e: MouseEvent) => {
      const container = containerRef.current;
      if (!container) return;

      const rect = container.getBoundingClientRect();
      let pos: number;

      if (isHorizontal) {
        pos = e.clientX - rect.left;
      } else {
        pos = e.clientY - rect.top;
      }

      const totalSize = isHorizontal ? rect.width : rect.height;
      const maxFirst = totalSize - minSecondPane - 4; // 4px for handle

      const clamped = Math.max(minFirstPane, Math.min(pos, maxFirst));
      setFirstPaneSize(clamped);
    };

    const handleMouseUp = () => {
      setDragging(false);
    };

    document.addEventListener("mousemove", handleMouseMove);
    document.addEventListener("mouseup", handleMouseUp);
    return () => {
      document.removeEventListener("mousemove", handleMouseMove);
      document.removeEventListener("mouseup", handleMouseUp);
    };
  }, [dragging, isHorizontal, minFirstPane, minSecondPane]);

  const firstStyle: React.CSSProperties = firstPaneSize != null
    ? { flexBasis: firstPaneSize, flexGrow: 0, flexShrink: 0 }
    : { flex: 1 };

  return (
    <div
      ref={containerRef}
      className={`resizable-splitter resizable-splitter--${direction}`}
      data-testid="resizable-splitter"
    >
      <div className="resizable-splitter__pane" style={firstStyle} data-testid="splitter-pane-first">
        {children[0]}
      </div>
      <div
        className={`resizable-splitter__handle ${dragging ? "resizable-splitter__handle--dragging" : ""}`}
        onMouseDown={handleMouseDown}
        data-testid="splitter-handle"
      />
      <div className="resizable-splitter__pane" style={{ flex: 1 }} data-testid="splitter-pane-second">
        {children[1]}
      </div>
    </div>
  );
}
