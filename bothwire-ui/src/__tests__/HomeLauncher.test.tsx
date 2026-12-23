// The home launcher (gh #240).
//
// The acceptance criteria are all behavioural and none of them are visible in a
// screenshot: one click to reconnect, ports connectable without the modal,
// profiles connectable, and an empty state that reads as guidance rather than
// as three broken containers. Each is asserted here.

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import HomeLauncher, { rankPorts } from "../components/HomeLauncher";
import type { AppSettings } from "../components/SettingsPanel";
import type { RecentConnection } from "../recents";

const SETTINGS = {
  default_baud: 57600,
  default_data_bits: 7,
  default_stop_bits: 2,
  default_parity: "even",
  default_flow_control: "hardware",
} as unknown as AppSettings;

interface PortRow {
  path: string;
  description?: string;
  port_type?: string;
}

const PORTS: PortRow[] = [
  { path: "/dev/ttyUSB0", description: "Quad RS232-HS", port_type: "usb" },
  { path: "/dev/ttyUSB1", description: "FT232R USB UART", port_type: "usb" },
];

const PROFILES = [
  {
    id: "p1",
    name: "Bench GPS",
    port: "/dev/ttyACM0",
    baud_rate: 9600,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
    last_used: null,
  },
];

const serialRecent = (port: string, baud = 115200): RecentConnection => ({
  kind: "serial",
  label: port,
  port,
  baud_rate: baud,
  data_bits: 8,
  stop_bits: 1,
  parity: "none",
  flow_control: "none",
  last_used: new Date(Date.now() - 60_000).toISOString(),
});

function mockBackend({ ports = PORTS, profiles = PROFILES }: { ports?: PortRow[]; profiles?: typeof PROFILES } = {}) {
  vi.mocked(invoke).mockImplementation((cmd: string) => {
    if (cmd === "list_ports") return Promise.resolve(ports as any);
    if (cmd === "profile_list") return Promise.resolve(profiles as any);
    return Promise.resolve(null as any);
  });
}

function renderLauncher(recents: RecentConnection[] = []) {
  const onConnect = vi.fn();
  const onNewConnection = vi.fn();
  render(
    <HomeLauncher
      recents={recents}
      settings={SETTINGS}
      onConnect={onConnect}
      onNewConnection={onNewConnection}
    />,
  );
  return { onConnect, onNewConnection };
}

describe("HomeLauncher", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockBackend();
  });
  afterEach(() => vi.useRealTimers());

  it("reconnects to the last-used device in one click", async () => {
    const { onConnect } = renderLauncher([serialRecent("/dev/ttyUSB0", 9600)]);
    await screen.findByTestId("home-recents");

    fireEvent.click(screen.getByTestId("home-recent-0"));

    // The click has to reproduce the *stored* settings, not the defaults —
    // otherwise "reconnect" silently reopens the port at the wrong speed.
    expect(onConnect).toHaveBeenCalledWith(
      expect.objectContaining({ type: "serial", port: "/dev/ttyUSB0", baud: 9600 }),
    );
  });

  it("connects an attached port without opening the modal, at the user's defaults", async () => {
    const { onConnect } = renderLauncher();
    await screen.findByTestId("home-ports");

    fireEvent.click(screen.getByTestId("home-port-0"));

    expect(onConnect).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "serial",
        port: "/dev/ttyUSB0",
        baud: 57600,
        dataBits: 7,
        stopBits: 2,
        parity: "even",
        flowControl: "hardware",
      }),
    );
  });

  it("connects a saved profile with the settings it was saved with", async () => {
    const { onConnect } = renderLauncher();
    await screen.findByTestId("home-profiles");

    fireEvent.click(screen.getByTestId("home-profile-0"));

    expect(onConnect).toHaveBeenCalledWith(
      expect.objectContaining({ port: "/dev/ttyACM0", baud: 9600 }),
    );
  });

  // gh #340: the saved profiles are where the profile manager is reached from.
  it("opens the profile manager from the saved profiles, and re-reads them after", async () => {
    const onManageProfiles = vi.fn();
    const { rerender } = render(
      <HomeLauncher
        recents={[]}
        settings={SETTINGS}
        onConnect={vi.fn()}
        onNewConnection={vi.fn()}
        onManageProfiles={onManageProfiles}
      />,
    );
    await screen.findByTestId("home-profiles");
    fireEvent.click(screen.getByRole("button", { name: "Manage profiles…" }));
    expect(onManageProfiles).toHaveBeenCalled();

    const reads = () => vi.mocked(invoke).mock.calls.filter((c) => c[0] === "profile_list").length;
    const before = reads();
    rerender(
      <HomeLauncher
        recents={[]}
        settings={SETTINGS}
        onConnect={vi.fn()}
        onNewConnection={vi.fn()}
        onManageProfiles={onManageProfiles}
        profilesRevision={1}
      />,
    );
    await vi.waitFor(() => expect(reads()).toBe(before + 1));
  });

  it("lists a port once — under Recent, with its last-used settings", async () => {
    renderLauncher([serialRecent("/dev/ttyUSB0", 9600)]);
    await screen.findByTestId("home-ports");

    // /dev/ttyUSB0 is both attached and remembered. Showing it twice would
    // offer the same device at two different speeds with nothing to tell them
    // apart.
    const ports = screen.getByTestId("home-ports");
    expect(ports.textContent).toContain("/dev/ttyUSB1");
    expect(ports.textContent).not.toContain("/dev/ttyUSB0");
  });

  it("disables a remembered port that is not plugged in, and says why", async () => {
    renderLauncher([serialRecent("/dev/ttyS4")]);
    await screen.findByTestId("home-recents");

    const row = screen.getByTestId("home-recent-0") as HTMLButtonElement;
    // Offering a click that can only fail is worse than showing it greyed:
    // the device is absent, so not even the gh #219 "who holds this port"
    // machinery has anything useful to say.
    expect(row.disabled).toBe(true);
    expect(row.textContent).toContain("not attached");
  });

  it("keeps an SSH recent clickable — it has no port to be attached to", async () => {
    const ssh: RecentConnection = {
      kind: "ssh",
      label: "pi@rpi",
      host: "rpi",
      ssh_port: 22,
      username: "pi",
      last_used: new Date().toISOString(),
    };
    const { onConnect } = renderLauncher([ssh]);
    await screen.findByTestId("home-recents");

    fireEvent.click(screen.getByTestId("home-recent-0"));
    expect(onConnect).toHaveBeenCalledWith(
      expect.objectContaining({ type: "ssh", host: "rpi", username: "pi" }),
    );
  });

  it("reads as guidance when there is nothing to offer at all", async () => {
    mockBackend({ ports: [], profiles: [] });
    const { onConnect } = renderLauncher([]);

    await screen.findByTestId("home-empty");
    // Three empty containers would be the wrong answer here.
    expect(screen.queryByTestId("home-recents")).toBeNull();
    expect(screen.queryByTestId("home-ports")).toBeNull();
    expect(screen.queryByTestId("home-profiles")).toBeNull();
    expect(screen.getByTestId("home-empty").textContent).toMatch(/Plug in a serial device/);

    // ...and the two things you *can* do from nothing are right there.
    expect(screen.getByTestId("home-new-connection")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("home-local-shell"));
    expect(onConnect).toHaveBeenCalledWith(expect.objectContaining({ type: "shell" }));
  });

  it("keeps New Connection reachable when there is plenty to offer", async () => {
    const { onNewConnection } = renderLauncher([serialRecent("/dev/ttyUSB0")]);
    await screen.findByTestId("home-recents");
    fireEvent.click(screen.getByTestId("home-new-connection"));
    expect(onNewConnection).toHaveBeenCalled();
  });

  // gh #342: home has no toolbar, so its action row carries what a first
  // launch needs — the same row whether or not there is anything listed.
  it.each([
    ["with things to list", () => mockBackend(), "home-profiles"],
    ["with nothing to list", () => mockBackend({ ports: [], profiles: [] }), "home-empty"],
  ])("offers Local Shell, Modbus and Settings %s", async (_, backend, loaded) => {
    backend();
    const onConnect = vi.fn();
    const onOpenModbus = vi.fn();
    const onOpenSettings = vi.fn();
    render(
      <HomeLauncher
        recents={[]}
        settings={SETTINGS}
        onConnect={onConnect}
        onNewConnection={vi.fn()}
        onOpenModbus={onOpenModbus}
        onOpenSettings={onOpenSettings}
      />,
    );
    await screen.findByTestId(loaded);

    fireEvent.click(screen.getByRole("button", { name: "Local Shell" }));
    expect(onConnect).toHaveBeenCalledWith(expect.objectContaining({ type: "shell" }));
    fireEvent.click(screen.getByRole("button", { name: "Modbus" }));
    expect(onOpenModbus).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(onOpenSettings).toHaveBeenCalled();
  });

  it("notices a device plugged in while the screen is open", async () => {
    vi.useFakeTimers();
    mockBackend({ ports: [], profiles: [] });
    renderLauncher([]);
    await vi.waitFor(() => expect(screen.getByTestId("home-empty")).toBeInTheDocument());

    // A device appearing *while looking at this screen* is the case the screen
    // exists for, and there is no hotplug event to subscribe to.
    mockBackend({ ports: PORTS, profiles: [] });
    await vi.advanceTimersByTimeAsync(3100);
    await vi.waitFor(() => expect(screen.getByTestId("home-ports")).toBeInTheDocument());
  });

  it("stops polling once it unmounts", async () => {
    vi.useFakeTimers();
    const { unmount } = render(
      <HomeLauncher recents={[]} settings={SETTINGS} onConnect={vi.fn()} onNewConnection={vi.fn()} />,
    );
    await vi.waitFor(() => expect(screen.getByTestId("home-launcher")).toBeInTheDocument());
    unmount();

    const before = vi.mocked(invoke).mock.calls.length;
    await vi.advanceTimersByTimeAsync(10_000);
    // Otherwise the launcher keeps enumerating ports behind a live terminal.
    expect(vi.mocked(invoke).mock.calls.length).toBe(before);
  });
  it("shows the plausible ports first and keeps the rest in the dialog", async () => {
    // A real box enumerates every /dev/ttyS* stub whether or not a UART is
    // behind it — this repo's own CI machine reports forty-odd. Listing them
    // all on the home screen would be worse than the void it replaces.
    const many: PortRow[] = [
      ...Array.from({ length: 8 }, (_, i) => ({ path: `/dev/ttyS${i}`, port_type: "unknown" })),
      { path: "/dev/ttyUSB0", description: "Quad RS232-HS", port_type: "usb" },
    ];
    mockBackend({ ports: many, profiles: [] });
    const { onNewConnection } = renderLauncher();
    await screen.findByTestId("home-ports");

    // The thing someone plugged in on purpose comes first...
    expect(screen.getByTestId("home-port-0").textContent).toContain("/dev/ttyUSB0");
    // ...six rows at most...
    expect(screen.queryByTestId("home-port-6")).toBeNull();
    // ...and the remainder is offered, not silently dropped.
    fireEvent.click(screen.getByTestId("home-more-ports"));
    expect(onNewConnection).toHaveBeenCalled();
  });

  it("says nothing about extra ports when they all fit", async () => {
    mockBackend({ ports: PORTS, profiles: [] });
    renderLauncher();
    await screen.findByTestId("home-ports");
    expect(screen.queryByTestId("home-more-ports")).toBeNull();
  });
});

describe("rankPorts", () => {
  it("ranks USB and virtual ports above bare ttyS stubs, order preserved", () => {
    const ranked = rankPorts([
      { path: "/dev/ttyS0", port_type: "unknown" },
      { path: "/dev/ttyUSB1", port_type: "usb" },
      { path: "/tmp/pty-0", port_type: "virtual" },
      { path: "/dev/ttyS1", port_type: "unknown" },
    ]);
    expect(ranked.map((p) => p.path)).toEqual([
      "/dev/ttyUSB1",
      "/tmp/pty-0",
      "/dev/ttyS0",
      "/dev/ttyS1",
    ]);
  });

  it("keeps a ttyS port that reports a real device above a bare one", () => {
    // "Almost always a stub" is not "always": an industrial PC really does have
    // working ttyS ports, and one that names a device is evidence of that.
    const ranked = rankPorts([
      { path: "/dev/ttyS0", port_type: "unknown" },
      { path: "/dev/ttyS1", port_type: "pci", description: "16550A" },
    ]);
    expect(ranked[0].path).toBe("/dev/ttyS1");
  });
});
