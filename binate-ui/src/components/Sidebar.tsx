import { useState, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { Lightning, Plugs, PlugsConnected, Plus, X, ArrowsLeftRight } from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";
import ContextMenu from "./ContextMenu";

export interface SessionInfo {
  id: string;
  sessionType?: string;
  portName: string;
  baudRate: number;
  connected: boolean;
  /** Optional user-supplied display name (set via rename). Falls back to portName. */
  customName?: string;
  /** Socket clients attached right now — a script, the CLI, or an agent via
   *  MCP (gh #182). Non-zero means this session is being driven from outside. */
  clientCount?: number;
  /** Display-only: an outside client is attached (or just was — see the linger
   *  in App.tsx). Kept separate from clientCount so the lingering visual state
   *  doesn't masquerade as backend truth. */
  driven?: boolean;
}

interface SidebarProps {
  sessions: SessionInfo[];
  selectedSessionId: string | null;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onNewConnection: () => void;
  onSaveProfile?: (id: string) => void;
  getSessionIcon?: (type: string) => Icon;
}

function getDefaultIcon(type: string): Icon {
  if (type === "router") return ArrowsLeftRight;
  return PlugsConnected;
}

function Sidebar({
  sessions,
  selectedSessionId,
  onSelectSession,
  onCloseSession,
  onNewConnection,
  onSaveProfile,
  getSessionIcon,
}: SidebarProps) {
  const { t } = useTranslation();
  const [contextMenu, setContextMenu] = useState<{
    sessionId: string;
    x: number;
    y: number;
  } | null>(null);

  const handleContextMenu = useCallback(
    (e: React.MouseEvent, sessionId: string) => {
      e.preventDefault();
      setContextMenu({ sessionId, x: e.clientX, y: e.clientY });
    },
    []
  );

  return (
    <div className="sidebar">
      <div className="sidebar-header">
        <span className="sidebar-title">{t("sidebar.title")}</span>
        <button
          className="icon-button"
          onClick={onNewConnection}
          title={t("sidebar.newConnection")}
        >
          <Plus size={16} weight="bold" />
        </button>
      </div>

      <div className="sidebar-sessions">
        {sessions.length === 0 && (
          <div className="sidebar-empty">{t("sidebar.noActiveSessions")}</div>
        )}

        {sessions.map((session) => {
          // A dropped session gets an unplugged icon, not just a dimmer shade of
          // the connected one — color alone is too weak a signal (gh #179).
          const IconComponent = !session.connected
            ? Plugs
            : getSessionIcon
            ? getSessionIcon(session.sessionType || "serial")
            : getDefaultIcon(session.sessionType || "serial");
          const subtitle =
            session.sessionType === "shell"
              ? t("sidebar.localShell")
              : session.sessionType === "router"
              ? t("sidebar.router")
              : session.sessionType === "ssh"
              ? session.portName
              : t("sidebar.baud", { rate: session.baudRate });

          return (
            <div
              key={session.id}
              className={`sidebar-session ${
                session.id === selectedSessionId ? "selected" : ""
              } ${session.connected ? "" : "disconnected"} ${
                session.driven ? "driven" : ""
              }`}
              data-connected={session.connected ? "true" : "false"}
              data-driven={session.driven ? "true" : "false"}
              onClick={() => onSelectSession(session.id)}
              onContextMenu={(e) => handleContextMenu(e, session.id)}
              title={
                session.connected
                  ? undefined
                  : t("sidebar.sessionDisconnected")
              }
            >
              <IconComponent
                size={16}
                className={`session-icon ${session.connected ? "connected" : ""}`}
              />
              <div className="session-info">
                <span className="session-port">{session.customName || session.portName}</span>
                <span className="session-baud">{subtitle}</span>
              </div>
              {session.driven && (
                <Lightning
                  size={13}
                  weight="fill"
                  className="session-driven"
                  data-testid={`session-driven-${session.id}`}
                  aria-label={t("sidebar.sessionDriven")}
                >
                  <title>{t("sidebar.sessionDriven")}</title>
                </Lightning>
              )}
              <button
                className="session-close"
                onClick={(e) => {
                  e.stopPropagation();
                  onCloseSession(session.id);
                }}
                title={t("sidebar.closeSession")}
              >
                <X size={12} />
              </button>
            </div>
          );
        })}
      </div>

      {contextMenu && (
        <ContextMenu
          position={{ x: contextMenu.x, y: contextMenu.y }}
          onClose={() => setContextMenu(null)}
          items={[
            ...(onSaveProfile
              ? [{ label: t("sidebar.saveAsProfile"), onClick: () => onSaveProfile(contextMenu.sessionId) }]
              : []),
            { label: t("sidebar.close"), onClick: () => onCloseSession(contextMenu.sessionId) },
          ]}
        />
      )}
    </div>
  );
}

export default Sidebar;
