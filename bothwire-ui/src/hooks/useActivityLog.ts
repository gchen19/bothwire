import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ActivityEntry } from "../components/ActivityFeed";

/** An entry in the global feed carries the session it came from (gh #230). */
export interface GlobalActivityEntry extends ActivityEntry {
  session_id: string;
  session_label?: string | null;
}

/** How many entries to hold per scope. Matches the backend ring (gh #221). */
const MAX_ENTRIES = 500;

/**
 * Activity for one app-owned session, or for every session at once (gh #230).
 *
 * Backfilled from the backend on open and on session change, then kept live by
 * the `session-activity` event the socket server already emits on every change
 * (gh #221). Backfill first is not optional: the ring predates the panel being
 * opened, and a feed that started from events alone would show nothing until
 * the next write and silently lose everything before it.
 *
 * `scope` is a session id, or `"all"` for the global feed.
 */
export default function useActivityLog(scope: string | null) {
  const [entries, setEntries] = useState<GlobalActivityEntry[]>([]);
  const [error, setError] = useState<string | null>(null);
  const scopeRef = useRef(scope);
  scopeRef.current = scope;

  const refresh = useCallback(async () => {
    const current = scopeRef.current;
    if (!current) {
      setEntries([]);
      return;
    }
    try {
      const result =
        current === "all"
          ? await invoke<{ entries?: GlobalActivityEntry[] }>("all_sessions_activity", {})
          : await invoke<{ entries?: GlobalActivityEntry[] }>("session_activity", {
              sessionId: current,
            });
      // The scope may have changed while this was in flight; a late reply for a
      // session the user has already left would render the wrong log.
      if (scopeRef.current !== current) return;
      // `Array.isArray`, not `?? []` — a command that answers with something
      // unexpected must render nothing, not put a non-array into state
      // (gh #267 was exactly this, via `[].entries`).
      setEntries(Array.isArray(result?.entries) ? result.entries.slice(-MAX_ENTRIES) : []);
      setError(null);
    } catch (e) {
      if (scopeRef.current !== current) return;
      setEntries([]);
      setError(String(e));
    }
  }, []);

  // Backfill on open and whenever the scope changes.
  useEffect(() => {
    void refresh();
  }, [scope, refresh]);

  // Live updates. The event carries the session's most recent entries rather
  // than a delta, so a single-session scope replaces wholesale; the global feed
  // re-reads, because merging one session's tail into an interleaved timeline
  // correctly is more work than asking the backend that already knows.
  useEffect(() => {
    if (!scope) return;
    let cancelled = false;
    const un = listen<{ sessionId?: string; entries?: ActivityEntry[] }>(
      "session-activity",
      (event) => {
        if (cancelled) return;
        const payload = event?.payload;
        if (!payload) return;
        if (scopeRef.current === "all") {
          void refresh();
          return;
        }
        if (payload.sessionId !== scopeRef.current) return;
        void refresh();
      },
    );
    return () => {
      cancelled = true;
      void un.then((f) => f()).catch(() => {});
    };
  }, [scope, refresh]);

  return { entries, error, refresh };
}
