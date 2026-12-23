import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** When a session's port last went and last came back (ms since the epoch). */
interface PortLink {
  lostAt: number | null;
  returnedAt: number | null;
  /** Current auto-reconnect attempt; 0 when not retrying. */
  attempt: number;
}

interface PortLinkFields {
  lost_at?: number | null;
  returned_at?: number | null;
  reconnect_attempt?: number;
  connected?: boolean;
}

const NO_LINK: PortLink = { lostAt: null, returnedAt: null, attempt: 0 };

const toLink = (s: PortLinkFields | null | undefined): PortLink => ({
  lostAt: s?.lost_at ?? null,
  returnedAt: s?.returned_at ?? null,
  attempt: s?.reconnect_attempt ?? 0,
});

/**
 * Follow one session's port as it drops and returns, and reconnect it by hand
 * (gh #360).
 *
 * `session-status` carries the times, but once a port is gone the backend only
 * reports changes, so a newly selected session asks for its state too.
 */
export function usePortLink(sessionId: string | null | undefined) {
  // Everything is tagged with its session, so a late answer for the previous
  // one is ignored rather than shown under the wrong name.
  const [link, setLink] = useState<{ id: string } & PortLink>({ id: "", ...NO_LINK });
  const [attempt, setAttempt] = useState<{ id: string; busy: boolean; error: string }>({
    id: "",
    busy: false,
    error: "",
  });

  useEffect(() => {
    if (!sessionId) return;
    let live = true;
    let heard = false;
    const unlisten = listen<PortLinkFields & { sessionId?: string }>("session-status", (event) => {
      if (!live || event.payload?.sessionId !== sessionId) return;
      heard = true;
      setLink({ id: sessionId, ...toLink(event.payload) });
      // Why an earlier press failed says nothing about the next drop.
      if (event.payload.connected) setAttempt((a) => (a.error ? { ...a, error: "" } : a));
    });
    invoke<PortLinkFields>("session_status", { sessionId })
      // An event that got here first is newer than this answer.
      .then((s) => live && !heard && setLink({ id: sessionId, ...toLink(s) }))
      .catch(() => {});
    return () => {
      live = false;
      unlisten.then((f) => f());
    };
  }, [sessionId]);

  const reconnect = useCallback(async () => {
    if (!sessionId) return;
    setAttempt({ id: sessionId, busy: true, error: "" });
    try {
      await invoke("reconnect_session", { sessionId });
      setAttempt({ id: sessionId, busy: false, error: "" });
    } catch (e) {
      setAttempt({ id: sessionId, busy: false, error: String(e) });
    }
  }, [sessionId]);

  const mine = attempt.id === sessionId;
  return {
    ...(link.id === sessionId ? link : NO_LINK),
    reconnect,
    reconnecting: mine && attempt.busy,
    error: mine ? attempt.error : "",
  };
}
