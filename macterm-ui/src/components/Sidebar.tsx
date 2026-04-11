import { PlugsConnected, Plus, X } from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";

export interface SessionInfo {
  id: string;
  sessionType?: string;
  portName: string;
  baudRate: number;
  connected: boolean;
}

interface SidebarProps {
  sessions: SessionInfo[];
  selectedSessionId: string | null;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onNewConnection: () => void;
  getSessionIcon?: (type: string) => Icon;
}

function Sidebar({
  sessions,
  selectedSessionId,
  onSelectSession,
  onCloseSession,
  onNewConnection,
  getSessionIcon,
}: SidebarProps) {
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
            : PlugsConnected;
          const subtitle =
            session.sessionType === "shell"
              ? "Local Shell"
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
            >
              <IconComponent
                size={16}
                className={`session-icon ${session.connected ? "connected" : ""}`}
              />
              <div className="session-info">
                <span className="session-port">{session.portName}</span>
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
    </div>
  );
}

export default Sidebar;
