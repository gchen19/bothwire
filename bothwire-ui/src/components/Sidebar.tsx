import { useState, useCallback } from "react";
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
import { DRIVEN_MARK_ROOM, sessionLabel, type SessionFolder } from "../utils/sessionFolder";

export interface SessionInfo {
  id: string;
  sessionType?: string;
  portName: string;
  baudRate: number;
  connected: boolean;
  /** Optional user-supplied display name (set via rename). Falls back to portName. */
  customName?: string;
  /** Where a shell or SSH session is, if known (gh #445). Only shown, never saved. */
  folder?: SessionFolder;
  /**
   * Pre-rendered second line for session types whose subtitle can't be derived
   * from portName/baudRate — e.g. Modbus shows "RTU /dev/cu.usbserial-X @ 19200"
   * or "TCP host:502" (gh #191). Falls back to the per-type default when unset.
   */
  subtitle?: string;
  /** Socket clients attached right now — a script, the CLI, or an agent via
   *  MCP (gh #182). Non-zero means this session is being driven from outside. */
  clientCount?: number;
  /** Display-only: an outside client is attached (or just was — see the linger
   *  in App.tsx). Kept separate from clientCount so the lingering visual state
   *  doesn't masquerade as backend truth. */
  driven?: boolean;
  /** Discovered on another process's socket (gh #186). The app does not own its
   *  lifecycle: it is read-only here, and closing the window leaves it running. */
  external?: boolean;
  /** `"direct"` for a headless `bothwire direct` session, `"gui"` for another app. */
  externalHost?: string;
  /** Owning process id, when it reports one — what you'd need to stop it. */
  externalPid?: number;
  /** Answered its socket but isn't usable: busy, paused, or wedged. */
  unresponsive?: boolean;
  /** A script run owns this (external) session right now — gh #220. */
  runActive?: boolean;
  /** Who is attached (gh #221) — richer than `clientCount`, when known. */
  clients?: Array<{ id: number; name?: string | null; kind?: string | null; pid?: number | null }>;
  bytesSent?: number;
  bytesReceived?: number;
}

/** True for the Modbus client + server/simulator session types (gh #191). */
export function isModbusSessionType(type?: string): boolean {
  return type === "modbus" || type === "modbus-server";
}

/**
 * Sessions-pane display mode (gh #192).
 *
 * - `expanded` — the full list, drag-resizable between {@link SIDEBAR_MIN_WIDTH}
 *   and {@link SIDEBAR_MAX_WIDTH}.
 * - `rail` — a {@link SIDEBAR_RAIL_WIDTH}px icon-only strip that still shows
 *   every session's connection state + selection and can switch sessions.
 * - `hidden` — unmounted entirely; the toolbar keeps a way back.
 */
export type SidebarMode = "expanded" | "rail" | "hidden";

/** Cycle order used by Cmd+Shift+S and the toolbar List button. */
export const SIDEBAR_MODES: SidebarMode[] = ["expanded", "rail", "hidden"];

export const SIDEBAR_MIN_WIDTH = 160;
export const SIDEBAR_MAX_WIDTH = 400;
export const SIDEBAR_DEFAULT_WIDTH = 220;
export const SIDEBAR_RAIL_WIDTH = 44;

/**
 * Below this window width an `expanded` pane is *displayed* as the rail
 * (gh #202). This overrides presentation only — the persisted `sidebar_mode`
 * keeps whatever the user chose, so widening the window restores the full list
 * and resizing never rewrites the preference. See `effectiveSidebarMode` in
 * `App.tsx`.
 */
export const SIDEBAR_AUTO_RAIL_BREAKPOINT = 900;

/** Next mode in the expanded → rail → hidden → expanded cycle. */
export function nextSidebarMode(mode: SidebarMode): SidebarMode {
  const idx = SIDEBAR_MODES.indexOf(mode);
  if (idx === -1) return "rail"; // unknown mode behaves like "expanded"
  return SIDEBAR_MODES[(idx + 1) % SIDEBAR_MODES.length];
}

/** Coerce a persisted string into a valid mode (unknown/missing → expanded). */
export function normalizeSidebarMode(value: unknown): SidebarMode {
  return SIDEBAR_MODES.includes(value as SidebarMode)
    ? (value as SidebarMode)
    : "expanded";
}

/** Clamp a width (px) into the resizable range; non-finite → the default. */
export function clampSidebarWidth(width: number): number {
  if (!Number.isFinite(width)) return SIDEBAR_DEFAULT_WIDTH;
  return Math.max(
    SIDEBAR_MIN_WIDTH,
    Math.min(SIDEBAR_MAX_WIDTH, Math.round(width))
  );
}

/** Room for a folder in a row (px): without the icon, the close button and the
 *  space around them. */
function folderRoom(width: number, driven?: boolean): number {
  return clampSidebarWidth(width) - 75 - (driven ? DRIVEN_MARK_ROOM : 0);
}

/**
 * Whether "Save as Profile" applies to a session (gh #340). A profile is a
 * serial port and its framing, so it fits only a serial session this app owns:
 * a shell, SSH, router or Modbus session has nothing a profile could hold, and
 * an external one isn't ours to describe.
 */
export function canSaveAsProfile(s: SessionInfo | undefined): boolean {
  return !!s && !s.external && (s.sessionType ?? "serial") === "serial";
}

interface SidebarProps {
  sessions: SessionInfo[];
  selectedSessionId: string | null;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onNewConnection: () => void;
  onSaveProfile?: (id: string) => void;
  getSessionIcon?: (type: string) => Icon;
  /** Display mode. Defaults to the full list. */
  mode?: SidebarMode;
  /** Current width (px) in expanded mode. */
  width?: number;
  /** Live width during a drag (not persisted). */
  onResize?: (width: number) => void;
  /** Final width when the drag ends — the caller persists this. */
  onResizeCommit?: (width: number) => void;
  /** Double-clicking the rail asks to go back to the expanded list. */
  onExpand?: () => void;
}

function getDefaultIcon(type: string): Icon {
  if (type === "router") return ArrowsLeftRight;
  if (type === "modbus") return Broadcast;
  if (type === "modbus-server") return HardDrives;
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
  mode = "expanded",
  width = SIDEBAR_DEFAULT_WIDTH,
  onResize,
  onResizeCommit,
  onExpand,
}: SidebarProps) {
  const { t } = useTranslation();
  const [contextMenu, setContextMenu] = useState<{
    sessionId: string;
    x: number;
    y: number;
  } | null>(null);
  const [dragging, setDragging] = useState(false);

  const handleContextMenu = useCallback(
    (e: React.MouseEvent, sessionId: string) => {
      e.preventDefault();
      setContextMenu({ sessionId, x: e.clientX, y: e.clientY });
    },
    []
  );

  /**
   * Keyboard access to a session row (gh #322). The rows were `<div onClick>`,
   * so with the sessions pane expanded a keyboard user could not select a
   * session at all, nor reach its menu. Enter/Space select; Shift+F10 and the
   * Menu key open the context menu at the row, the platform-standard keys for
   * it. Only the row's own keydowns — a press on its close button is that
   * button's.
   */
  const handleRowKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLElement>, sessionId: string) => {
      if (e.target !== e.currentTarget) return;
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        onSelectSession(sessionId);
      } else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
        e.preventDefault();
        const rect = e.currentTarget.getBoundingClientRect();
        setContextMenu({ sessionId, x: rect.left + 8, y: rect.bottom });
      }
    },
    [onSelectSession]
  );

  /** Arrow-key resize for the pane's edge — the drag's keyboard twin (gh #322). */
  const handleResizerKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const step = e.shiftKey ? 96 : 16;
      let next: number | null = null;
      if (e.key === "ArrowLeft") next = width - step;
      else if (e.key === "ArrowRight") next = width + step;
      else if (e.key === "Home") next = SIDEBAR_MIN_WIDTH;
      else if (e.key === "End") next = SIDEBAR_MAX_WIDTH;
      if (next === null) return;
      e.preventDefault();
      const clamped = clampSidebarWidth(next);
      onResize?.(clamped);
      onResizeCommit?.(clamped);
    },
    [width, onResize, onResizeCommit]
  );

  // Drag-to-resize: mirrors the inline panel splitter in App.tsx — clamp against
  // the min/max, update live through onResize, persist once on mouseup.
  const handleResizeStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const startX = e.clientX;
      const startWidth = width;
      const widthAt = (ev: MouseEvent) =>
        clampSidebarWidth(startWidth + (ev.clientX - startX));

      const onMove = (ev: MouseEvent) => onResize?.(widthAt(ev));
      const onUp = (ev: MouseEvent) => {
        document.removeEventListener("mousemove", onMove);
        document.removeEventListener("mouseup", onUp);
        setDragging(false);
        onResizeCommit?.(widthAt(ev));
      };

      setDragging(true);
      document.addEventListener("mousemove", onMove);
      document.addEventListener("mouseup", onUp);
    },
    [width, onResize, onResizeCommit]
  );

  const contextMenuEl = contextMenu && (
    <ContextMenu
      position={{ x: contextMenu.x, y: contextMenu.y }}
      onClose={() => setContextMenu(null)}
      label={(() => {
        const s = sessions.find((x) => x.id === contextMenu.sessionId);
        return s && sessionLabel(s).text;
      })()}
      items={
        sessions.find((s) => s.id === contextMenu.sessionId)?.external
          ? // An external session has no actions here on purpose: this app
            // doesn't own it, so the only honest menu is an explanation
            // (gh #186).
            [{ label: t("sidebar.externalSessionMenuNote"), onClick: () => setContextMenu(null) }]
          : [
              ...(onSaveProfile &&
              canSaveAsProfile(sessions.find((s) => s.id === contextMenu.sessionId))
                ? [
                    {
                      label: t("sidebar.saveAsProfile"),
                      onClick: () => onSaveProfile(contextMenu.sessionId),
                    },
                  ]
                : []),
              { label: t("sidebar.close"), onClick: () => onCloseSession(contextMenu.sessionId) },
            ]
      }
    />
  );

  const iconFor = (session: SessionInfo): Icon => {
    // A dropped session gets an unplugged icon, not just a dimmer shade of the
    // connected one — color alone is too weak a signal (gh #179). Checked before
    // the type lookup so it holds in the rail too, where the icon is the only
    // thing rendered (gh #192).
    if (!session.connected) return Plugs;
    const type = session.sessionType || "serial";
    return getSessionIcon ? getSessionIcon(type) : getDefaultIcon(type);
  };

  // Hidden: nothing to render — the toolbar keeps the way back (gh #192).
  if (mode === "hidden") return null;

  if (mode === "rail") {
    return (
      <div
        className="sidebar sidebar--rail"
        data-testid="sidebar-rail"
        style={{ width: SIDEBAR_RAIL_WIDTH, minWidth: SIDEBAR_RAIL_WIDTH }}
        title={t("sidebar.expandHint")}
        onDoubleClick={() => onExpand?.()}
      >
        <div className="sidebar-rail-header">
          <button
            className="icon-button"
            onClick={onNewConnection}
            title={t("sidebar.newConnection")}
            aria-label={t("sidebar.newConnection")}
          >
            <Plus size={16} weight="bold" />
          </button>
        </div>

        <div className="sidebar-rail-sessions">
          {sessions.map((session) => {
            const IconComponent = iconFor(session);
            const label = sessionLabel(session).full;
            const selected = session.id === selectedSessionId;
            return (
              <button
                key={session.id}
                type="button"
                className={`sidebar-rail-session ${selected ? "selected" : ""}`}
                data-testid={`rail-session-${session.id}`}
                title={label}
                aria-label={label}
                aria-current={selected ? "true" : undefined}
                onClick={() => onSelectSession(session.id)}
                onContextMenu={(e) => handleContextMenu(e, session.id)}
                onKeyDown={(e) => {
                  // A real button already handles Enter/Space; only the menu
                  // keys need adding.
                  if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
                    handleRowKeyDown(e, session.id);
                  }
                }}
              >
                <IconComponent
                  size={18}
                  className={`session-icon ${session.connected ? "connected" : ""}`}
                />
              </button>
            );
          })}
        </div>

        {contextMenuEl}
      </div>
    );
  }

  return (
    <div
      className="sidebar"
      data-testid="sidebar"
      style={{ width: clampSidebarWidth(width), minWidth: SIDEBAR_MIN_WIDTH }}
    >
      <div className="sidebar-header">
        <span className="sidebar-title">{t("sidebar.title")}</span>
        <button
          className="icon-button"
          onClick={onNewConnection}
          title={t("sidebar.newConnection")}
          aria-label={t("sidebar.newConnection")}
          data-testid="sidebar-new-connection"
        >
          <Plus size={16} weight="bold" />
        </button>
      </div>

      <div className="sidebar-sessions">
        {sessions.length === 0 && (
          <div className="sidebar-empty">{t("sidebar.noActiveSessions")}</div>
        )}

        {sessions.map((session) => {
          const IconComponent = iconFor(session);
          // A row has two lines: a host and a folder share them.
          const label = sessionLabel(session, folderRoom(width, session.driven));
          const folderLine = label.name && label.folder;
          const subtitle =
            session.subtitle ??
            (session.sessionType === "shell"
              ? t("sidebar.localShell")
              : session.sessionType === "router"
              ? t("sidebar.router")
              : session.sessionType === "ssh"
              ? session.portName
              : isModbusSessionType(session.sessionType)
              ? session.portName
              : t("sidebar.baud", { rate: session.baudRate }));

          return (
            <div
              key={session.id}
              className={`sidebar-session ${
                session.id === selectedSessionId ? "selected" : ""
              } ${session.connected ? "" : "disconnected"} ${
                session.driven ? "driven" : ""
              } ${session.external ? "external" : ""}`}
              data-connected={session.connected ? "true" : "false"}
              data-driven={session.driven ? "true" : "false"}
              data-external={session.external ? "true" : "false"}
              onClick={() => onSelectSession(session.id)}
              onContextMenu={(e) => handleContextMenu(e, session.id)}
              onKeyDown={(e) => handleRowKeyDown(e, session.id)}
              // A Tab stop, so the list is reachable without a pointer
              // (gh #322). No `role="button"`: the row holds its own close
              // button, and a button inside a button is invalid ARIA.
              tabIndex={0}
              aria-current={session.id === selectedSessionId ? "true" : undefined}
              data-testid={`sidebar-session-${session.id}`}
              data-session-type={session.sessionType || "serial"}
              title={
                session.external
                  ? t("sidebar.externalSessionHint")
                  : [
                      session.folder && label.full,
                      !session.connected && t("sidebar.sessionDisconnected"),
                    ]
                      .filter(Boolean)
                      .join(" — ") || undefined
              }
            >
              <IconComponent
                size={16}
                className={`session-icon ${session.connected ? "connected" : ""}`}
              />
              <div className="session-info">
                <span className="session-port">{label.name || label.folder}</span>
                <span className={`session-baud ${folderLine ? "session-folder" : ""}`}>
                  {folderLine || subtitle}
                </span>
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
              {session.external && (
                <ArrowSquareOut
                  size={13}
                  weight="bold"
                  className="session-external"
                  data-testid={`session-external-${session.id}`}
                  aria-label={t("sidebar.externalSession")}
                >
                  <title>{t("sidebar.externalSession")}</title>
                </ArrowSquareOut>
              )}
              {/* No close button on an external row: this app didn't open that
                  port and must not be the thing that ends it (gh #186). The row
                  goes away when its owning process does. */}
              {!session.external && (
                <button
                  className="session-close"
                  onClick={(e) => {
                    e.stopPropagation();
                    onCloseSession(session.id);
                  }}
                  title={t("sidebar.closeSession")}
                  aria-label={t("sidebar.closeSession")}
                  data-testid={`sidebar-close-${session.id}`}
                >
                  <X size={12} />
                </button>
              )}
            </div>
          );
        })}
      </div>

      <div
        className={`sidebar-resizer ${dragging ? "dragging" : ""}`}
        data-testid="sidebar-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label={t("sidebar.resize")}
        title={t("sidebar.resize")}
        // Focusable and arrow-key resizable, like every ResizableSplitter
        // (gh #238). This edge was the one boundary #238 did not reach, and a
        // focusable separator needs a value to announce.
        tabIndex={0}
        aria-valuenow={clampSidebarWidth(width)}
        aria-valuemin={SIDEBAR_MIN_WIDTH}
        aria-valuemax={SIDEBAR_MAX_WIDTH}
        onKeyDown={handleResizerKeyDown}
        onMouseDown={handleResizeStart}
      />

      {contextMenuEl}
    </div>
  );
}

export default Sidebar;
