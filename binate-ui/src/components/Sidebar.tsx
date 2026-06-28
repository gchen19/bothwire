import { useState, useCallback } from "react";
import { PlugsConnected, Plus, X, Swap } from "@phosphor-icons/react";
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
  if (type === "router") return Swap;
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
        <span className="sidebar-title">Sessions</span>
        <button
          className="icon-button"
          onClick={onNewConnection}
          title="New Connection"
        >
          <Plus size={16} weight="bold" />
        </button>
      </div>

      <div className="sidebar-sessions">
        {sessions.length === 0 && (
          <div className="sidebar-empty">No active sessions</div>
        )}

        {sessions.map((session) => {
          const IconComponent = getSessionIcon
            ? getSessionIcon(session.sessionType || "serial")
            : getDefaultIcon(session.sessionType || "serial");
          const subtitle =
            session.sessionType === "shell"
              ? "Local Shell"
              : session.sessionType === "router"
              ? "Router"
              : session.sessionType === "ssh"
              ? session.portName
              : `${session.baudRate} baud`;

          return (
            <div
              key={session.id}
              className={`sidebar-session ${
                session.id === selectedSessionId ? "selected" : ""
              }`}
              onClick={() => onSelectSession(session.id)}
              onContextMenu={(e) => handleContextMenu(e, session.id)}
            >
              <IconComponent
                size={16}
                className={`session-icon ${session.connected ? "connected" : ""}`}
              />
              <div className="session-info">
                <span className="session-port">{session.customName || session.portName}</span>
                <span className="session-baud">{subtitle}</span>
              </div>
              <button
                className="session-close"
                onClick={(e) => {
                  e.stopPropagation();
                  onCloseSession(session.id);
                }}
                title="Close session"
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
              ? [{ label: "Save as Profile", onClick: () => onSaveProfile(contextMenu.sessionId) }]
              : []),
            { label: "Close", onClick: () => onCloseSession(contextMenu.sessionId) },
          ]}
        />
      )}
    </div>
  );
}

export default Sidebar;
