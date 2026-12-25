import { useState, useCallback, useRef, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
  Lightning,
  Plugs,
  PlugsConnected,
  Plus,
  X,
  ArrowsLeftRight,
  Broadcast,
  HardDrives,
  ArrowSquareOut,
} from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";
import ContextMenu from "./ContextMenu";
import { canSaveAsProfile, type SessionInfo } from "./Sidebar";
import { DRIVEN_MARK_ROOM, sessionLabel, TAB_FOLDER_ROOM } from "../utils/sessionFolder";

interface TabStripProps {
  sessions: SessionInfo[];
  selectedSessionId: string | null;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onNewConnection: () => void;
  onRenameSession?: (id: string, name: string) => void;
  onSaveProfile?: (id: string) => void;
  getSessionIcon?: (type: string) => Icon;
}

function getDefaultIcon(type: string): Icon {
  if (type === "router") return ArrowsLeftRight;
  if (type === "modbus") return Broadcast;
  if (type === "modbus-server") return HardDrives;
  return PlugsConnected;
}

function TabStrip({
  sessions,
  selectedSessionId,
  onSelectSession,
  onCloseSession,
  onNewConnection,
  onRenameSession,
  onSaveProfile,
  getSessionIcon,
}: TabStripProps) {
  const { t } = useTranslation();
  const [contextMenu, setContextMenu] = useState<{
    sessionId: string;
    x: number;
    y: number;
  } | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const renameInputRef = useRef<HTMLInputElement>(null);
  /** What the rename started from. */
  const renameStart = useRef("");

  const handleContextMenu = useCallback(
    (e: React.MouseEvent, sessionId: string) => {
      e.preventDefault();
      setContextMenu({ sessionId, x: e.clientX, y: e.clientY });
    },
    []
  );

  /**
   * Keyboard access to a tab (gh #322): the tabs were `<div onClick>`, so a
   * keyboard user could not switch sessions in the tabs layout. Enter/Space
   * select, F2 renames (the platform convention, and the double-click's only
   * keyboard route), and Shift+F10 or the Menu key opens the context menu.
   * Only the tab's own keydowns — its close button and rename input handle
   * their own.
   */
  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLDivElement>, session: SessionInfo) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelectSession(session.id);
    } else if (e.key === "F2" && onRenameSession) {
      e.preventDefault();
      startRename(session);
    } else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      const rect = e.currentTarget.getBoundingClientRect();
      setContextMenu({ sessionId: session.id, x: rect.left + 8, y: rect.bottom });
    }
  };

  const startRename = useCallback(
    (session: SessionInfo) => {
      setRenamingId(session.id);
      const { name, folder } = sessionLabel(session);
      renameStart.current = name || folder;
      setRenameValue(renameStart.current);
    },
    []
  );

  const commitRename = useCallback(() => {
    if (renamingId !== null) {
      const trimmed = renameValue.trim();
      // Unchanged is not a name: the folder would stop following the shell.
      if (trimmed.length > 0 && trimmed !== renameStart.current.trim() && onRenameSession) {
        onRenameSession(renamingId, trimmed);
      }
    }
    setRenamingId(null);
    setRenameValue("");
  }, [renamingId, renameValue, onRenameSession]);

  const cancelRename = useCallback(() => {
    setRenamingId(null);
    setRenameValue("");
  }, []);

  useEffect(() => {
    if (renamingId !== null) {
      renameInputRef.current?.focus();
      renameInputRef.current?.select();
    }
  }, [renamingId]);

  return (
    <div className="tab-strip" data-testid="tab-strip">
      <div className="tab-strip-tabs">
        {sessions.map((session) => {
          // Unplugged icon for a dropped session — same reasoning as Sidebar,
          // color alone is too weak a signal (gh #179).
          const IconComponent = !session.connected
            ? Plugs
            : getSessionIcon
            ? getSessionIcon(session.sessionType || "serial")
            : getDefaultIcon(session.sessionType || "serial");
          const label = sessionLabel(
            session,
            TAB_FOLDER_ROOM - (session.driven ? DRIVEN_MARK_ROOM : 0)
          );
          const isRenaming = renamingId === session.id;
          // Modbus tabs put transport + endpoint in the tooltip — the tab
          // itself is too narrow to show a second line (gh #191).
          const tooltip = session.subtitle ? `${label.full} — ${session.subtitle}` : label.full;

          return (
            <div
              key={session.id}
              className={`tab ${session.id === selectedSessionId ? "selected" : ""} ${
                session.connected ? "" : "disconnected"
              } ${session.driven ? "driven" : ""} ${
                session.external ? "external" : ""
              } ${label.name && label.folder ? "with-folder" : ""}`}
              data-connected={session.connected ? "true" : "false"}
              data-driven={session.driven ? "true" : "false"}
              data-external={session.external ? "true" : "false"}
              onClick={() => onSelectSession(session.id)}
              onContextMenu={(e) => handleContextMenu(e, session.id)}
              onDoubleClick={() => onRenameSession && startRename(session)}
              onKeyDown={(e) => handleTabKeyDown(e, session)}
              // A Tab stop (gh #322). Not `role="tab"`: the tab holds its own
              // close button, and a tab's children are presentational.
              tabIndex={0}
              aria-current={session.id === selectedSessionId ? "true" : undefined}
              title={
                session.connected
                  ? tooltip
                  : `${tooltip} — ${t("tabStrip.sessionDisconnected")}`
              }
              data-testid={`tab-${session.id}`}
              data-session-type={session.sessionType || "serial"}
            >
              <IconComponent
                size={14}
                className={`session-icon ${session.connected ? "connected" : ""}`}
              />
              {isRenaming ? (
                <input
                  ref={renameInputRef}
                  className="tab-rename-input"
                  value={renameValue}
                  onChange={(e) => setRenameValue(e.target.value)}
                  onClick={(e) => e.stopPropagation()}
                  onBlur={commitRename}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitRename();
                    else if (e.key === "Escape") cancelRename();
                  }}
                  data-testid={`tab-rename-input-${session.id}`}
                />
              ) : (
                <>
                  {label.name && <span className="tab-label">{label.name}</span>}
                  {label.folder && <span className="tab-label tab-folder">{label.folder}</span>}
                </>
              )}
              {session.driven && (
                <Lightning
                  size={12}
                  weight="fill"
                  className="session-driven"
                  data-testid={`tab-driven-${session.id}`}
                  aria-label={t("tabStrip.sessionDriven")}
                >
                  <title>{t("tabStrip.sessionDriven")}</title>
                </Lightning>
              )}
              {session.external && (
                <ArrowSquareOut
                  size={12}
                  weight="bold"
                  className="session-external"
                  data-testid={`tab-external-${session.id}`}
                  aria-label={t("sidebar.externalSession")}
                >
                  <title>{t("sidebar.externalSession")}</title>
                </ArrowSquareOut>
              )}
              {/* External sessions belong to another process — this app must
                  not offer to end one (gh #186). */}
              {!session.external && (
                <button
                  className="tab-close"
                  onClick={(e) => {
                    e.stopPropagation();
                    onCloseSession(session.id);
                  }}
                  title={t("tabStrip.closeSession")}
                  aria-label={t("tabStrip.closeSession")}
                  data-testid={`tab-close-${session.id}`}
                >
                  <X size={12} />
                </button>
              )}
            </div>
          );
        })}
      </div>

      <button
        className="tab-new"
        onClick={onNewConnection}
        title={t("tabStrip.newConnection")}
        aria-label={t("tabStrip.newConnection")}
        data-testid="tab-new-connection"
      >
        <Plus size={16} weight="bold" />
      </button>

      {contextMenu && (
        <ContextMenu
          position={{ x: contextMenu.x, y: contextMenu.y }}
          onClose={() => setContextMenu(null)}
          label={(() => {
            const s = sessions.find((x) => x.id === contextMenu.sessionId);
            return s && sessionLabel(s).text;
          })()}
          items={[
            ...(onRenameSession
              ? [
                  {
                    label: t("tabStrip.rename"),
                    onClick: () => {
                      const s = sessions.find((x) => x.id === contextMenu.sessionId);
                      if (s) startRename(s);
                    },
                  },
                ]
              : []),
            ...(onSaveProfile &&
            canSaveAsProfile(sessions.find((s) => s.id === contextMenu.sessionId))
              ? [{ label: t("tabStrip.saveAsProfile"), onClick: () => onSaveProfile(contextMenu.sessionId) }]
              : []),
            ...(sessions.find((s) => s.id === contextMenu.sessionId)?.external
              ? []
              : [
                  {
                    label: t("common.close"),
                    onClick: () => onCloseSession(contextMenu.sessionId),
                  },
                ]),
          ]}
        />
      )}
    </div>
  );
}

export default TabStrip;
