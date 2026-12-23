import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  ArrowsClockwise,
  Broadcast,
  ClockCounterClockwise,
  Gear,
  Globe,
  PlugsConnected,
  Terminal,
  UsbIcon,
  FloppyDisk,
  ArrowsLeftRight,
} from "@phosphor-icons/react";
import type { ConnectionConfig } from "./ConnectionDialog";
import { configFromProfile, type ConnectionProfile } from "./ProfileManager";
import type { AppSettings } from "./SettingsPanel";
import {
  configFromRecent,
  framingLabel,
  type RecentConnection,
} from "../recents";

interface PortInfo {
  path: string;
  description?: string;
  /** "usb" | "pci" | "bluetooth" | "virtual" | "unknown" (from serial.rs). */
  port_type?: string;
}

/**
 * How many detected ports the launcher will show.
 *
 * The list is a shortcut, not an inventory: this repo's own CI box enumerates
 * forty-odd ports, because Linux reports every `/dev/ttyS*` stub whether or not
 * a UART exists behind it. Forty rows on the home screen would be worse than
 * the void this replaces, so the rest stay in the dialog, which is the right
 * place for a complete list.
 */
const MAX_PORTS_SHOWN = 6;

/**
 * Most-likely-first, keeping enumeration order within each group.
 *
 * A USB adapter is something someone plugged in on purpose; `/dev/ttyS4` is
 * almost always a motherboard stub with nothing behind it. Ranking rather than
 * filtering, because "almost always" is not "always" — an industrial PC really
 * does have working `ttyS` ports, and they are still reachable, just lower.
 */
export function rankPorts(ports: PortInfo[]): PortInfo[] {
  const rank = (p: PortInfo) => {
    if (p.port_type === "usb" || p.port_type === "virtual") return 0;
    if (/\/tty(S|USB)?\d+$/.test(p.path) && p.port_type === "unknown" && !p.description) return 2;
    return 1;
  };
  return ports
    .map((p, i) => ({ p, i, r: rank(p) }))
    .sort((a, b) => a.r - b.r || a.i - b.i)
    .map((x) => x.p);
}

interface HomeLauncherProps {
  /** Persisted recents, most recent first. */
  recents: RecentConnection[];
  /** Serial defaults, for connecting a detected port without the dialog. */
  settings: AppSettings | null;
  onConnect: (config: ConnectionConfig) => void;
  onNewConnection: () => void;
  /** Open the Modbus panel — gh #342. Home has no toolbar to find it on. */
  onOpenModbus?: () => void;
  /** Open Settings — gh #342. Without this it was reachable only by shortcut. */
  onOpenSettings?: () => void;
  /** Open the profile manager (rename, edit, delete) — gh #340. */
  onManageProfiles?: () => void;
  /** Bumped by the owner when profiles change elsewhere (the profile manager),
   *  so the saved-profiles list re-reads them. */
  profilesRevision?: number;
}

/** How often to re-enumerate ports while the launcher is on screen. */
const PORT_POLL_MS = 3000;

/**
 * The home screen (gh #240).
 *
 * It used to be ~85% empty with one button, so the most common thing anyone does
 * with a serial terminal — reconnect to the device they were just using — cost
 * seven interactions, every launch. This puts the likely next action one click
 * away: what you last used, what is plugged in right now, and what you saved.
 *
 * The wordmark stays the header rather than being buried under lists. It is the
 * app's one full-bleed moment and the issue asks for it to stay deliberate; the
 * lists sit in a bounded column beneath it rather than filling edge to edge.
 */
export default function HomeLauncher({
  recents,
  settings,
  onConnect,
  onNewConnection,
  onOpenModbus,
  onOpenSettings,
  onManageProfiles,
  profilesRevision = 0,
}: HomeLauncherProps) {
  const { t, i18n } = useTranslation();
  const [ports, setPorts] = useState<PortInfo[]>([]);
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [refreshing, setRefreshing] = useState(false);

  const loadPorts = useCallback(async () => {
    try {
      setPorts(await invoke<PortInfo[]>("list_ports"));
    } catch (e) {
      console.error("Failed to list ports:", e);
    }
  }, []);

  const loadProfiles = useCallback(async () => {
    try {
      setProfiles(await invoke<ConnectionProfile[]>("profile_list"));
    } catch (e) {
      console.error("Failed to load profiles:", e);
    }
  }, []);

  // Poll while the launcher is mounted. A device plugged in *while looking at
  // this screen* is exactly the case the screen exists for, and there is no
  // hotplug event to subscribe to — the dialog has a manual refresh button for
  // the same reason. Polling stops the moment a session opens and the launcher
  // unmounts, so it never runs behind a live terminal.
  useEffect(() => {
    void loadPorts();
    const id = setInterval(() => void loadPorts(), PORT_POLL_MS);
    const onFocus = () => void loadPorts();
    window.addEventListener("focus", onFocus);
    return () => {
      clearInterval(id);
      window.removeEventListener("focus", onFocus);
    };
  }, [loadPorts]);

  useEffect(() => {
    void loadProfiles();
  }, [loadProfiles, profilesRevision]);

  const handleRefresh = async () => {
    setRefreshing(true);
    await Promise.all([loadPorts(), loadProfiles()]);
    setRefreshing(false);
  };

  const attached = useMemo(() => new Set(ports.map((p) => p.path)), [ports]);

  // Ports already named by a recent are shown *there*, with their last-used
  // settings, rather than twice with different ones.
  const recentPorts = useMemo(
    () => new Set(recents.filter((r) => r.kind === "serial" && r.port).map((r) => r.port!)),
    [recents],
  );
  const rankedPorts = useMemo(
    () => rankPorts(ports.filter((p) => !recentPorts.has(p.path))),
    [ports, recentPorts],
  );
  const unlistedPorts = useMemo(
    () => rankedPorts.slice(0, MAX_PORTS_SHOWN),
    [rankedPorts],
  );
  const hiddenPortCount = rankedPorts.length - unlistedPorts.length;

  const relative = useMemo(() => {
    // `Intl` rather than a hand-rolled "2m ago" so the string follows the UI
    // language like everything else on this screen.
    const rtf = new Intl.RelativeTimeFormat(i18n.language, { numeric: "auto" });
    return (iso: string) => {
      const then = Date.parse(iso);
      if (Number.isNaN(then)) return "";
      const secs = Math.round((then - Date.now()) / 1000);
      const units: [Intl.RelativeTimeFormatUnit, number][] = [
        ["second", 60],
        ["minute", 60],
        ["hour", 24],
        ["day", 7],
        ["week", 4.35],
        ["month", 12],
      ];
      let value = secs;
      for (const [unit, step] of units) {
        if (Math.abs(value) < step) return rtf.format(Math.round(value), unit);
        value /= step;
      }
      return rtf.format(Math.round(value), "year");
    };
  }, [i18n.language]);

  /** Connect a detected port at this user's configured serial defaults. */
  const connectPort = (path: string) =>
    onConnect({
      type: "serial",
      port: path,
      baud: settings?.default_baud ?? 115200,
      dataBits: settings?.default_data_bits ?? 8,
      stopBits: settings?.default_stop_bits ?? 1,
      parity: settings?.default_parity ?? "none",
      flowControl: settings?.default_flow_control ?? "none",
      host: "",
      sshPort: 22,
      username: "",
      identityFile: "",
    });

  const connectProfile = (p: ConnectionProfile) => onConnect(configFromProfile(p));

  const connectShell = () =>
    onConnect({
      type: "shell",
      port: "",
      baud: 115200,
      dataBits: 8,
      stopBits: 1,
      parity: "none",
      flowControl: "none",
      host: "",
      sshPort: 22,
      username: "",
      identityFile: "",
    });

  const iconFor = (kind: RecentConnection["kind"]) => {
    if (kind === "ssh") return <Globe size={16} />;
    if (kind === "shell") return <Terminal size={16} />;
    if (kind === "router") return <ArrowsLeftRight size={16} />;
    return <UsbIcon size={16} />;
  };

  /**
   * A serial recent whose port is not currently attached cannot be opened, so
   * it is disabled and says why. Offering a click that can only fail — with the
   * gh #219 "who holds this port" machinery never even reached, because the
   * device is absent — would be worse than showing nothing.
   */
  const unavailable = (r: RecentConnection) =>
    r.kind === "serial" && !!r.port && !attached.has(r.port);

  const nothingToShow =
    recents.length === 0 && ports.length === 0 && profiles.length === 0;

  /**
   * One action row for both states (gh #342). Local Shell used to live only in
   * the empty state, so once anything was listed a shell cost three steps
   * through the dialog. Modbus and Settings are here because home renders no
   * toolbar: from here they were a dialog tab away and a shortcut away. Refresh
   * re-reads the lists, so it only shows when there are lists.
   */
  const actions = (
    <div className="home-actions">
      <button
        className="welcome-connect-btn"
        onClick={onNewConnection}
        data-testid="home-new-connection"
      >
        <PlugsConnected size={20} />
        {t("welcome.newConnection")}
      </button>
      <button
        className="home-secondary-btn"
        onClick={connectShell}
        data-testid="home-local-shell"
      >
        <Terminal size={16} />
        {t("home.localShell")}
      </button>
      {onOpenModbus && (
        <button
          className="home-secondary-btn"
          onClick={onOpenModbus}
          data-testid="home-modbus"
        >
          <Broadcast size={16} />
          {t("home.modbus")}
        </button>
      )}
      {!nothingToShow && (
        <button
          className="home-secondary-btn"
          onClick={handleRefresh}
          title={t("home.refresh")}
          aria-label={t("home.refresh")}
          data-testid="home-refresh"
        >
          <ArrowsClockwise size={16} className={refreshing ? "spinning" : ""} />
        </button>
      )}
      {onOpenSettings && (
        <button
          className="home-secondary-btn"
          onClick={onOpenSettings}
          title={t("toolbar.settings")}
          aria-label={t("toolbar.settings")}
          data-testid="home-settings"
        >
          <Gear size={16} />
        </button>
      )}
    </div>
  );

  return (
    <div className="home-launcher" data-testid="home-launcher">
      <div className="home-inner">
        <header className="home-header">
          <h1>Bothwire</h1>
          <p>{t("welcome.subtitle")}</p>
        </header>

        {nothingToShow ? (
          <div className="home-empty" data-testid="home-empty">
            <p className="home-empty-text">{t("home.emptyGuidance")}</p>
            {actions}
          </div>
        ) : (
          <>
            <div className="home-sections">
              {recents.length > 0 && (
                <section className="home-section" data-testid="home-recents">
                  <h2 className="home-section-title">
                    <ClockCounterClockwise size={13} />
                    {t("home.recent")}
                  </h2>
                  <ul className="home-list">
                    {recents.map((r, i) => (
                      <li key={`${r.kind}-${r.label}-${i}`}>
                        <button
                          className="home-row"
                          onClick={() => onConnect(configFromRecent(r))}
                          disabled={unavailable(r)}
                          title={
                            unavailable(r)
                              ? t("home.portNotAttached", { port: r.port })
                              : t("home.reconnectTo", { name: r.label })
                          }
                          data-testid={`home-recent-${i}`}
                        >
                          <span className="home-row-icon">{iconFor(r.kind)}</span>
                          <span className="home-row-name">{r.label}</span>
                          <span className="home-row-meta">{framingLabel(r)}</span>
                          <span className="home-row-when">
                            {unavailable(r)
                              ? t("home.notAttached")
                              : relative(r.last_used)}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                </section>
              )}

              {unlistedPorts.length > 0 && (
                <section className="home-section" data-testid="home-ports">
                  <h2 className="home-section-title">
                    <UsbIcon size={13} />
                    {t("home.detectedPorts")}
                  </h2>
                  <ul className="home-list">
                    {unlistedPorts.map((p, i) => (
                      <li key={p.path}>
                        <button
                          className="home-row"
                          onClick={() => connectPort(p.path)}
                          title={t("home.connectAtDefaults", {
                            baud: settings?.default_baud ?? 115200,
                          })}
                          data-testid={`home-port-${i}`}
                        >
                          <span className="home-row-icon">
                            <UsbIcon size={16} />
                          </span>
                          <span className="home-row-name">{p.path}</span>
                          <span className="home-row-meta">{p.description ?? ""}</span>
                          <span className="home-row-when">
                            {settings?.default_baud ?? 115200}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                  {hiddenPortCount > 0 && (
                    <button
                      className="home-more-link"
                      onClick={onNewConnection}
                      data-testid="home-more-ports"
                    >
                      {t("home.morePorts", { count: hiddenPortCount })}
                    </button>
                  )}
                </section>
              )}

              {profiles.length > 0 && (
                <section className="home-section" data-testid="home-profiles">
                  <h2 className="home-section-title">
                    <FloppyDisk size={13} />
                    {t("home.savedProfiles")}
                  </h2>
                  <ul className="home-list">
                    {profiles.map((p, i) => (
                      <li key={p.id}>
                        <button
                          className="home-row"
                          onClick={() => connectProfile(p)}
                          title={t("home.connectProfile", { name: p.name })}
                          data-testid={`home-profile-${i}`}
                        >
                          <span className="home-row-icon">
                            <FloppyDisk size={16} />
                          </span>
                          <span className="home-row-name">{p.name}</span>
                          <span className="home-row-meta">{p.port}</span>
                          <span className="home-row-when">{p.baud_rate}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
                  {onManageProfiles && (
                    <button
                      className="home-more-link"
                      onClick={onManageProfiles}
                      data-testid="home-manage-profiles"
                    >
                      {t("home.manageProfiles")}
                    </button>
                  )}
                </section>
              )}
            </div>

            {actions}
          </>
        )}
      </div>
    </div>
  );
}
