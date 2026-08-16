import { useTranslation } from "react-i18next";
import { ArrowSquareOut, Warning } from "@phosphor-icons/react";
import type { SessionInfo } from "./Sidebar";

/**
 * What the app shows for a session it doesn't own (gh #186).
 *
 * Read-only on purpose. The port belongs to another process — a headless
 * `binate direct`, or a second app window — and every control the normal
 * session view offers (send, break, DTR, close) is that process's to exercise.
 * Rendering a disabled terminal would imply the app could take over; a status
 * card says plainly what this is and who owns it.
 *
 * The numbers refresh with each discovery sweep, so byte counters ticking is
 * the liveness signal: you can see the session working without touching it.
 */
export default function ExternalSessionPane({ session }: { session: SessionInfo }) {
  const { t } = useTranslation();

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
    [t("externalSession.clients"), String(session.clientCount ?? 0)],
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

      <p className="external-session-footnote">{t("externalSession.footnote")}</p>
    </div>
  );
}
