// Streaming an external session's traffic into the pane (gh #226).
//
// `discover_external_sessions` says *what exists*; this says *what it's
// saying*. The backend holds one subscription per followed session and pushes
// `external-rx` / `external-hex` events; this hook owns the lifetime of that
// subscription and the bounded buffers the pane renders.
//
// Attachment is scoped deliberately. Unlike a discovery `ping`, a subscriber
// counts as a driving client on the far side — the other process will show its
// own "driven from outside" indicator while we watch — so we attach only while
// an external session is selected and this window is visible, and detach as
// soon as either stops being true.

import { useEffect, useRef, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** Live RX chunk, as `push_rx_event` sends it. */
export interface ExternalRxChunk {
  bytes: string;
  text: string;
  length: number;
  timestamp: string;
}

/** One hex line, as `push_hex_event` sends it. */
export interface ExternalHexEntry {
  offset: number;
  hex: string;
  ascii: string;
  direction: string;
  timestamp: string;
}

/**
 * How much stream to keep. The pane is a monitor, not a scrollback archive —
 * an unbounded buffer on a chatty device is a memory leak with a UI.
 */
export const MAX_RX_CHARS = 20000;
export const MAX_HEX_ENTRIES = 500;

export interface ExternalFollowState {
  /** True while the backend holds a live subscription. */
  attached: boolean;
  /** Text of everything received since attaching (bounded, oldest trimmed). */
  rxText: string;
  hexEntries: ExternalHexEntry[];
  /** Set when the far side went away while we were watching. */
  ended: boolean;
  error: string | null;
}

/** Append `chunk` to `text`, trimming from the front past the cap. */
export function appendBounded(text: string, chunk: string, max = MAX_RX_CHARS): string {
  const next = text + chunk;
  return next.length > max ? next.slice(next.length - max) : next;
}

/** Append `entry`, dropping the oldest past the cap. */
export function appendEntry<T>(entries: T[], entry: T, max = MAX_HEX_ENTRIES): T[] {
  const next = entries.length >= max ? entries.slice(entries.length - max + 1) : entries.slice();
  next.push(entry);
  return next;
}

type EventEnvelope<T> = { sessionId: string; data: T };

/**
 * Follow `sessionId` for as long as it is non-null and the document is visible.
 *
 * Buffers reset when the session changes — showing one session's bytes under
 * another's header would be worse than showing nothing.
 */
export function useExternalFollow(sessionId: string | null): ExternalFollowState {
  const [attached, setAttached] = useState(false);
  const [rxText, setRxText] = useState("");
  const [hexEntries, setHexEntries] = useState<ExternalHexEntry[]>([]);
  const [ended, setEnded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Which session the buffers belong to, so a late event from the previous
  // session can't land in the new one's view.
  const currentId = useRef<string | null>(null);

  const reset = useCallback(() => {
    setRxText("");
    setHexEntries([]);
    setEnded(false);
    setError(null);
  }, []);

  useEffect(() => {
    currentId.current = sessionId;
    reset();
    if (!sessionId) {
      setAttached(false);
      return;
    }

    let cancelled = false;
    const unlisteners: Array<Promise<() => void>> = [];

    const attach = () => {
      invoke<{ started: boolean }>("external_follow_start", { sessionId })
        .then(() => {
          if (!cancelled) setAttached(true);
        })
        .catch((e) => {
          if (!cancelled) {
            setAttached(false);
            setError(String(e));
          }
        });
    };

    const detach = () => {
      setAttached(false);
      invoke("external_follow_stop", { sessionId }).catch(() => {});
    };

    unlisteners.push(
      listen<EventEnvelope<ExternalRxChunk>>("external-rx", (event) => {
        const { sessionId: id, data } = event.payload || ({} as never);
        if (id !== currentId.current || !data) return;
        setRxText((prev) => appendBounded(prev, data.text ?? ""));
      })
    );
    unlisteners.push(
      listen<EventEnvelope<ExternalHexEntry>>("external-hex", (event) => {
        const { sessionId: id, data } = event.payload || ({} as never);
        if (id !== currentId.current || !data) return;
        setHexEntries((prev) => appendEntry(prev, data));
      })
    );
    unlisteners.push(
      listen<EventEnvelope<null>>("external-follow-ended", (event) => {
        if (event.payload?.sessionId !== currentId.current) return;
        setAttached(false);
        setEnded(true);
      })
    );

    // Don't hold a client while the window is hidden — the far side would show
    // itself as driven by an app nobody is looking at.
    const onVisibility = () => {
      if (document.visibilityState === "hidden") detach();
      else attach();
    };
    document.addEventListener("visibilitychange", onVisibility);

    if (document.visibilityState !== "hidden") attach();

    return () => {
      cancelled = true;
      document.removeEventListener("visibilitychange", onVisibility);
      unlisteners.forEach((p) => p.then((f) => f()).catch(() => {}));
      invoke("external_follow_stop", { sessionId }).catch(() => {});
      setAttached(false);
    };
  }, [sessionId, reset]);

  return { attached, rxText, hexEntries, ended, error };
}
