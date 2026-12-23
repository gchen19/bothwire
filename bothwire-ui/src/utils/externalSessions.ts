// External sessions — the ones this app doesn't own (gh #186).
//
// A `bothwire direct` session started while the app was down, or with
// `--standalone` (gh #218), lives in another process. `list_sessions` can't see
// it, so `discover_external_sessions` probes the session sockets instead and
// these helpers fold the result into the sidebar's list.
//
// They are deliberately a *different class* of row, not fake local ones: the app
// does not own their lifecycle, closing the window must not end them, and every
// per-session control the UI offers (send, break, DTR, close) belongs to the
// process that opened the port. So they are read-only here, and marked as such.

import type { SessionInfo } from "../components/Sidebar";

/** One row as `discover_external_sessions` returns it. */
export interface ExternalSessionRow {
  id: string;
  socket: string;
  port: string;
  connected: boolean;
  /** `"direct"` = headless `bothwire direct`; `"gui"` = another app process. */
  host: string;
  pid?: number | null;
  bytes_sent: number;
  bytes_received: number;
  /** Clients driving that session right now, as its owner reports them. */
  clients: number;
  /** Answered the socket but not usably — busy, paused, or wedged. */
  unresponsive: boolean;
  /** A script run owns the session right now (gh #220). */
  run_active: boolean;
  /** Who is attached, not just how many (gh #221). */
  client_list?: ClientIdentity[];
}

/** One attached client, as `client_hello` described it (gh #221). */
export interface ClientIdentity {
  id: number;
  name?: string | null;
  kind?: string | null;
  pid?: number | null;
}

/** Render a client the way the backend's activity log does. */
export function describeClient(client: ClientIdentity): string {
  if (client.name && client.pid) return `${client.name} (pid ${client.pid})`;
  if (client.name) return client.name;
  if (client.pid) return `client ${client.id} (pid ${client.pid})`;
  return `client ${client.id}`;
}

export interface DiscoveryResult {
  sessions: ExternalSessionRow[];
  /** Socket files reaped because nothing was listening (phantom-row guard). */
  reaped: string[];
}

/** True for rows discovered on another process's socket. */
export function isExternalSession(session: Pick<SessionInfo, "external">): boolean {
  return session.external === true;
}

/**
 * Human-readable owner, used as the row's subtitle.
 *
 * The pid matters: it is what a user needs to find (or stop) the process that
 * actually holds the port, since the GUI deliberately won't do it for them.
 */
export function describeExternalOwner(row: ExternalSessionRow): string {
  const owner = row.host === "direct" ? "headless" : row.host === "gui" ? "another window" : "external";
  return row.pid ? `${owner} · pid ${row.pid}` : owner;
}

/** Convert a discovery row into a sidebar session. */
export function toExternalSessionInfo(
  row: ExternalSessionRow,
  previous?: SessionInfo
): SessionInfo {
  return {
    id: row.id,
    sessionType: "serial",
    portName: row.port || row.id,
    baudRate: previous?.baudRate ?? 0,
    connected: row.connected,
    external: true,
    externalHost: row.host,
    externalPid: row.pid ?? undefined,
    unresponsive: row.unresponsive,
    runActive: row.run_active,
    clients: row.client_list ?? [],
    clientCount: row.clients,
    bytesSent: row.bytes_sent,
    bytesReceived: row.bytes_received,
    subtitle: describeExternalOwner(row),
    ...(previous?.customName ? { customName: previous.customName } : {}),
  };
}

/**
 * Replace the external rows in `current` with `rows`, leaving locally-owned
 * sessions untouched.
 *
 * Rows that vanish are dropped, which is how "it disappears when that process
 * exits" happens — the backend reaps the dead socket, the next sweep doesn't
 * return it, and the row goes with it.
 */
export function mergeExternalSessions(
  current: SessionInfo[],
  rows: ExternalSessionRow[]
): SessionInfo[] {
  const byId = new Map(current.map((s) => [s.id, s]));
  const kept = current.filter((s) => !isExternalSession(s));
  const external = rows.map((row) => toExternalSessionInfo(row, byId.get(row.id)));
  // External rows sort below the app's own, so a discovery sweep never
  // reshuffles the list the user is working in.
  return [...kept, ...external];
}
