// Reconciling the frontend's session list with the backend registry (gh #178).
//
// The backend is the source of truth for which sessions exist — it is the only
// party that knows about sessions opened by the CLI, the MCP server, or a
// sibling window. But the frontend holds two things the backend does not:
//
//   * `customName`, set by renaming a tab, which lives only in the UI, and
//   * router sessions, which are client-side pseudo-sessions (id `router-…`)
//     driven by the router engine rather than the session registry.
//
// So this is a merge, not a replace: back-end rows win on existence and
// connection state, front-end rows keep their local decorations, and anything
// the backend has never heard of is preserved rather than dropped.

import type { SessionInfo } from "../components/Sidebar";
import type { SessionFolder } from "./sessionFolder";

/** A row as `list_sessions` / the `sessions-changed` event returns it. */
export interface BackendSession {
  id: string;
  sessionType?: string;
  name?: string;
  port?: string;
  baud?: number;
  connected?: boolean;
  clientCount?: number;
  folder?: SessionFolder;
}

/**
 * True for sessions `list_sessions` will never return, so a reconcile must not
 * take their absence as "closed elsewhere":
 *
 *  - router pseudo-sessions, which are client-side only, and
 *  - external sessions (gh #186), which belong to another process entirely and
 *    arrive through `discover_external_sessions` instead.
 */
export function isClientOnlySession(
  session: Pick<SessionInfo, "id" | "sessionType" | "external">
): boolean {
  return (
    session.external === true ||
    session.sessionType === "router" ||
    session.id.startsWith("router-")
  );
}

function toSessionInfo(row: BackendSession, previous?: SessionInfo): SessionInfo {
  return {
    id: row.id,
    sessionType: row.sessionType || previous?.sessionType || "serial",
    portName: row.port || row.name || previous?.portName || "",
    baudRate: row.baud ?? previous?.baudRate ?? 115200,
    connected: row.connected ?? false,
    clientCount: row.clientCount ?? previous?.clientCount ?? 0,
    // Renames live only in the UI, so they must survive every reconcile.
    ...(previous?.customName ? { customName: previous.customName } : {}),
    ...(row.folder ? { folder: row.folder } : {}),
  };
}

/**
 * Merge the backend's session list into the current UI list.
 *
 * Ordering keeps existing rows where they are — a background reconcile should
 * not reshuffle the sidebar under the user — and appends genuinely new rows at
 * the end.
 */
export function reconcileSessions(
  current: SessionInfo[],
  backend: BackendSession[]
): SessionInfo[] {
  const byId = new Map(current.map((s) => [s.id, s]));
  const merged: SessionInfo[] = [];

  for (const existing of current) {
    const row = backend.find((r) => r.id === existing.id);
    if (row) {
      merged.push(toSessionInfo(row, existing));
    } else if (isClientOnlySession(existing)) {
      // Router + external sessions aren't in the backend registry; the backend
      // not listing them means nothing.
      merged.push(existing);
    }
    // Otherwise the backend has dropped it — closed elsewhere, so drop it too.
  }

  for (const row of backend) {
    if (!byId.has(row.id)) merged.push(toSessionInfo(row));
  }

  return merged;
}

/**
 * Add a session, or update it in place if it is already listed.
 *
 * The backend emits `sessions-changed` from inside its create path, so the
 * event can land *before* the `connect` invoke resolves in the UI. A plain
 * append would then double-list the session it just created.
 */
export function upsertSession(
  current: SessionInfo[],
  session: SessionInfo
): SessionInfo[] {
  const index = current.findIndex((s) => s.id === session.id);
  if (index === -1) return [...current, session];
  const next = [...current];
  // The freshly-created row is more specific than the reconciled one (it has
  // the dialog's port/baud), but never clobber a rename or the folder.
  const { customName, folder } = current[index];
  next[index] = { ...session, ...(customName ? { customName } : {}), ...(folder ? { folder } : {}) };
  return next;
}

/**
 * Pick the selection after a reconcile. Keeps the current one when it survived,
 * otherwise falls back to the first remaining session (or nothing).
 */
export function resolveSelection(
  sessions: SessionInfo[],
  selected: string | null
): string | null {
  if (selected && sessions.some((s) => s.id === selected)) return selected;
  return sessions.length > 0 ? sessions[0].id : null;
}
