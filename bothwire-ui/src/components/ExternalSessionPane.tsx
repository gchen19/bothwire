import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ArrowSquareOut, Warning, Broadcast } from "@phosphor-icons/react";
import type { SessionInfo } from "./Sidebar";
import { useExternalFollow } from "../hooks/useExternalFollow";
import ExternalSessionControls from "./ExternalSessionControls";
import { describeClient } from "../utils/externalSessions";
import ActivityFeed, { type ActivityEntry } from "./ActivityFeed";

/**
 * What the app shows for a session it doesn't own (gh #186).
 *
 * Read-only on purpose. The port belongs to another process — a headless
 * `bothwire direct`, or a second app window — and every control the normal
 * session view offers (send, break, DTR, close) is that process's to exercise.
 * Rendering a disabled terminal would imply the app could take over; a status
 * card says plainly what this is and who owns it.
 *
 * The numbers refresh with each discovery sweep, so byte counters ticking is
 * the liveness signal: you can see the session working without touching it.
 *
 * The live stream (gh #226) is the one place this pane does touch the session:
 * subscribing makes us a client on the far side, which it will show. That's
 * honest, and it's why the banner says so.
 */
export default function ExternalSessionPane({ session }: { session: SessionInfo }) {
  const { t } = useTranslation();
  const { attached, rxText, hexEntries, ended, error } = useExternalFollow(session.id);
  const outputRef = useRef<HTMLPreElement>(null);

  // Who touched this session, and when (gh #221). Polled rather than pushed:
  // the far side is another process, and `activity_log` is a probe there, so
  // asking repeatedly costs nothing and never registers us as a client.
  const [activity, setActivity] = useState<ActivityEntry[]>([]);
  useEffect(() => {
    let cancelled = false;
    const fetchLog = () => {
      invoke<{ entries?: ActivityEntry[] }>("external_session_activity", {
        sessionId: session.id,
        limit: 50,
      })
        .then((result) => {
          // `Array.isArray`, not `?? []`. The far side is another process, so
          // the response shape is not ours to assume — and `??` only catches
          // null/undefined. A response of `[]` yields `[].entries`, which is
          // `Array.prototype.entries`: a *function*, which React's state setter
          // treats as an updater and calls, throwing "Cannot convert undefined
          // or null to object" from inside `useState` (gh #267).
          if (cancelled) return;
          setActivity(Array.isArray(result?.entries) ? result.entries : []);
        })
        .catch(() => {});
    };
    fetchLog();
    const timer = setInterval(fetchLog, 5000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [session.id]);

  // Follow the tail, the way a terminal does — but only when already at the
  // bottom would be wrong here: there is no scroll-back-to-read affordance yet,
  // so pin it.
  useEffect(() => {
    const el = outputRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [rxText]);

  const rows: Array<[string, string]> = [
    [t("externalSession.port"), session.portName || "—"],
    [
      t("externalSession.state"),
      session.unresponsive
        ? t("externalSession.stateUnresponsive")
        : session.connected
        ? t("externalSession.stateConnected")
        : t("externalSession.stateDisconnected"),
    ],
    [
      t("externalSession.owner"),
      session.externalHost === "direct"
        ? t("externalSession.ownerHeadless")
        : session.externalHost === "gui"
        ? t("externalSession.ownerOtherWindow")
        : t("externalSession.ownerUnknown"),
    ],
    ...(session.externalPid
      ? ([[t("externalSession.pid"), String(session.externalPid)]] as Array<[string, string]>)
      : []),
    [t("externalSession.bytesSent"), String(session.bytesSent ?? 0)],
    [t("externalSession.bytesReceived"), String(session.bytesReceived ?? 0)],
    [
      t("externalSession.clients"),
      // Who, not just how many (gh #221) — an anonymous client still shows as
      // `client <n>`, which at least distinguishes two of them.
      session.clients && session.clients.length > 0
        ? session.clients.map(describeClient).join(", ")
        : String(session.clientCount ?? 0),
    ],
    [t("externalSession.sessionId"), session.id],
  ];

  return (
    <div className="external-session-pane" data-testid="external-session-pane">
      <div className="external-session-header">
        <ArrowSquareOut size={20} weight="bold" />
        <div>
          <h2>{t("externalSession.title")}</h2>
          <p>{t("externalSession.subtitle")}</p>
        </div>
      </div>

      {session.unresponsive && (
        <div className="external-session-warning" data-testid="external-session-unresponsive">
          <Warning size={16} weight="fill" />
          <span>{t("externalSession.unresponsiveHint")}</span>
        </div>
      )}

      <dl className="external-session-facts">
        {rows.map(([label, value]) => (
          <div key={label} className="external-session-fact">
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>

      <div className="external-session-stream">
        <div className="external-session-stream-header">
          <Broadcast size={14} weight={attached ? "fill" : "regular"} />
          <span data-testid="external-stream-status">
            {ended
              ? t("externalSession.streamEnded")
              : attached
              ? t("externalSession.streamAttached")
              : error
              ? t("externalSession.streamError", { error })
              : t("externalSession.streamAttaching")}
          </span>
        </div>

        <pre
          className="external-session-output"
          data-testid="external-session-output"
          ref={outputRef}
        >
          {rxText || t("externalSession.streamWaiting")}
        </pre>

        {hexEntries.length > 0 && (
          <div className="external-session-hex" data-testid="external-session-hex">
            {hexEntries.slice(-12).map((entry, i) => (
              <div key={`${entry.timestamp}-${i}`} className="external-session-hex-row">
                <span className="external-session-hex-dir">{entry.direction}</span>
                <span className="external-session-hex-bytes">{entry.hex}</span>
                <span className="external-session-hex-ascii">{entry.ascii}</span>
              </div>
            ))}
          </div>
        )}
      </div>

      <ActivityFeed entries={activity} />

      <ExternalSessionControls session={session} />

      <p className="external-session-footnote">{t("externalSession.footnote")}</p>
    </div>
  );
}
