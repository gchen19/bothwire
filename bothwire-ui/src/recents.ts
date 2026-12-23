import type { ConnectionConfig } from "./components/ConnectionDialog";

/**
 * Recent connections (gh #240).
 *
 * The home screen offered one button, so reconnecting to the device you were
 * using five minutes ago cost seven interactions — open the modal, pick the
 * port, confirm baud, confirm four more fields, Connect — every launch.
 *
 * A recent is stored as enough of a `ConnectionConfig` to *reopen* the
 * connection, and is converted back into one on click, so a recent and a dialog
 * submit reach `handleConnect` by the same path. A second, parallel connect path
 * is how the two drift.
 *
 * Mirrors `RecentConnection` in `src-tauri/src/settings.rs`, which owns the
 * bound and the de-duplication — this module proposes a list, the backend
 * enforces its invariants.
 */
export interface RecentConnection {
  kind: "serial" | "ssh" | "shell" | "router";
  /** What the user sees, e.g. "/dev/ttyUSB0" or "pi@raspberrypi". */
  label: string;
  port?: string;
  baud_rate?: number;
  data_bits?: number;
  stop_bits?: number;
  parity?: string;
  flow_control?: string;
  host?: string;
  ssh_port?: number;
  username?: string;
  identity_file?: string;
  port_a?: string;
  port_b?: string;
  /** RFC 3339, UTC. */
  last_used: string;
}

/** Keep in step with `MAX_RECENT_CONNECTIONS` in settings.rs. */
export const MAX_RECENTS = 10;

/**
 * What makes two entries the same connection.
 *
 * Mirrors `RecentConnection::identity` in settings.rs, and excludes speed and
 * framing for the same reason: reopening a port at a different baud should
 * update one row and move it to the front, not leave two rows for one device.
 */
export function recentIdentity(r: RecentConnection): string {
  switch (r.kind) {
    case "serial":
      return `serial:${r.port ?? ""}`;
    case "ssh":
      return `ssh:${r.username ?? ""}@${r.host ?? ""}:${r.ssh_port ?? 22}`;
    case "router":
      return `router:${r.port_a ?? ""}|${r.port_b ?? ""}`;
    default:
      // A local shell has no target, so every one of them is one entry.
      return r.kind;
  }
}

/** Human label for a connection, used as the row's title. */
function labelFor(config: ConnectionConfig): string {
  switch (config.type) {
    case "ssh":
      return `${config.username}@${config.host}`;
    case "shell":
      return "Local Shell";
    case "router":
      return `${config.portA ?? "?"} ↔ ${config.portB ?? "?"}`;
    default:
      return config.port;
  }
}

/**
 * Build a recent from a config that has just connected successfully.
 *
 * Returns `null` for anything not worth reopening in one click — Modbus goes
 * through its own panel and has no `handleConnect` path, so an entry for it
 * would be a row that cannot do what it offers.
 */
export function recentFromConfig(
  config: ConnectionConfig,
  now: Date = new Date(),
): RecentConnection | null {
  if (config.type === "modbus") return null;
  const base = { label: labelFor(config), last_used: now.toISOString() };
  switch (config.type) {
    case "ssh":
      return {
        kind: "ssh",
        ...base,
        host: config.host,
        ssh_port: config.sshPort,
        username: config.username,
        ...(config.identityFile ? { identity_file: config.identityFile } : {}),
      };
    case "shell":
      return { kind: "shell", ...base };
    case "router":
      return { kind: "router", ...base, port_a: config.portA, port_b: config.portB };
    default:
      return {
        kind: "serial",
        ...base,
        port: config.port,
        baud_rate: config.baud,
        data_bits: config.dataBits,
        stop_bits: config.stopBits,
        parity: config.parity,
        flow_control: config.flowControl,
      };
  }
}

/**
 * The list with `entry` promoted to the front, its previous row removed.
 *
 * Bounded here as well as in Rust — not redundantly: this is what stops the
 * *rendered* list growing between a connect and the next settings reload, and
 * the backend's copy is what stops a bad write reaching disk.
 */
export function withRecent(
  list: RecentConnection[],
  entry: RecentConnection,
): RecentConnection[] {
  const id = recentIdentity(entry);
  return [entry, ...list.filter((r) => recentIdentity(r) !== id)].slice(0, MAX_RECENTS);
}

/** Turn a recent back into the config `handleConnect` takes. */
export function configFromRecent(r: RecentConnection): ConnectionConfig {
  return {
    type: r.kind,
    port: r.port ?? "",
    baud: r.baud_rate ?? 115200,
    dataBits: r.data_bits ?? 8,
    stopBits: r.stop_bits ?? 1,
    parity: r.parity ?? "none",
    flowControl: r.flow_control ?? "none",
    host: r.host ?? "",
    sshPort: r.ssh_port ?? 22,
    username: r.username ?? "",
    identityFile: r.identity_file ?? "",
    portA: r.port_a,
    portB: r.port_b,
  };
}

/** Serial framing in the conventional shorthand, e.g. "115200 8N1". */
export function framingLabel(r: RecentConnection): string {
  if (r.kind !== "serial") return "";
  const parityLetter = { none: "N", even: "E", odd: "O", mark: "M", space: "S" }[
    r.parity ?? "none"
  ] ?? "N";
  return `${r.baud_rate ?? ""} ${r.data_bits ?? 8}${parityLetter}${r.stop_bits ?? 1}`;
}
