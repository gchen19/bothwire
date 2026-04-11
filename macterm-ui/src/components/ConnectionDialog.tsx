import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowClockwise,
  FloppyDisk,
  PlugsConnected,
  Globe,
  Terminal,
} from "@phosphor-icons/react";
import type { ConnectionProfile } from "./ProfileManager";

interface PortInfo {
  path: string;
  description?: string;
}

interface ConnectionDialogProps {
  open: boolean;
  onClose: () => void;
  onConnect: (config: ConnectionConfig) => void;
}

export type ConnectionType = "serial" | "ssh" | "shell";

export interface ConnectionConfig {
  type: ConnectionType;
  // Serial fields
  port: string;
  baud: number;
  dataBits: number;
  stopBits: number;
  parity: string;
  flowControl: string;
  // SSH fields
  host: string;
  sshPort: number;
  username: string;
  identityFile: string;
}

const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

function ConnectionDialog({ open, onClose, onConnect }: ConnectionDialogProps) {
  const [activeTab, setActiveTab] = useState<ConnectionType>("serial");

  // Serial state
  const [ports, setPorts] = useState<PortInfo[]>([]);
  const [selectedPort, setSelectedPort] = useState("");
  const [baudRate, setBaudRate] = useState(115200);
  const [dataBits, setDataBits] = useState(8);
  const [stopBits, setStopBits] = useState(1);
  const [parity, setParity] = useState("none");
  const [flowControl, setFlowControl] = useState("none");
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [selectedProfile, setSelectedProfile] = useState("");
  const [saveProfileName, setSaveProfileName] = useState("");
  const [showSaveProfile, setShowSaveProfile] = useState(false);

  // SSH state
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState(22);
  const [sshUsername, setSshUsername] = useState("");
  const [sshIdentityFile, setSshIdentityFile] = useState("");

  const loadProfiles = useCallback(async () => {
    try {
      const result = await invoke<ConnectionProfile[]>("profile_list");
      setProfiles(result);
    } catch (e) {
      console.error("Failed to load profiles:", e);
    }
  }, []);

  const handleProfileSelect = (profileId: string) => {
    setSelectedProfile(profileId);
    const profile = profiles.find((p) => p.id === profileId);
    if (profile) {
      setSelectedPort(profile.port);
      setBaudRate(profile.baud_rate);
      setDataBits(profile.data_bits);
      setStopBits(profile.stop_bits);
      setParity(profile.parity);
      setFlowControl(profile.flow_control);
    }
  };

  const handleSaveAsProfile = async () => {
    if (!saveProfileName.trim()) return;
    const profile: ConnectionProfile = {
      id: crypto.randomUUID(),
      name: saveProfileName.trim(),
      port: selectedPort,
      baud_rate: baudRate,
      data_bits: dataBits,
      stop_bits: stopBits,
      parity: parity,
      flow_control: flowControl,
      last_used: null,
    };
    try {
      await invoke("profile_save", { profile });
      await loadProfiles();
      setSaveProfileName("");
      setShowSaveProfile(false);
    } catch (e) {
      console.error("Failed to save profile:", e);
    }
  };

  const refreshPorts = useCallback(async () => {
    try {
      const result = await invoke<PortInfo[]>("list_ports");
      setPorts(result);
      if (result.length > 0 && !selectedPort) {
        setSelectedPort(result[0].path);
      }
    } catch (e) {
      console.error("Failed to list ports:", e);
    }
  }, [selectedPort]);

  useEffect(() => {
    if (open) {
      refreshPorts();
      loadProfiles();
      setSelectedProfile("");
      setShowSaveProfile(false);
    }
  }, [open, refreshPorts, loadProfiles]);

  const handleConnect = () => {
    if (activeTab === "serial") {
      if (!selectedPort) return;
      onConnect({
        type: "serial",
        port: selectedPort,
        baud: baudRate,
        dataBits,
        stopBits,
        parity,
        flowControl,
        host: "",
        sshPort: 22,
        username: "",
        identityFile: "",
      });
    } else if (activeTab === "ssh") {
      if (!sshHost || !sshUsername) return;
      onConnect({
        type: "ssh",
        port: "",
        baud: 0,
        dataBits: 8,
        stopBits: 1,
        parity: "none",
        flowControl: "none",
        host: sshHost,
        sshPort,
        username: sshUsername,
        identityFile: sshIdentityFile,
      });
    } else {
      // shell
      onConnect({
        type: "shell",
        port: "",
        baud: 0,
        dataBits: 8,
        stopBits: 1,
        parity: "none",
        flowControl: "none",
        host: "",
        sshPort: 22,
        username: "",
        identityFile: "",
      });
    }
  };

  const isConnectDisabled = () => {
    if (activeTab === "serial") return !selectedPort;
    if (activeTab === "ssh") return !sshHost || !sshUsername;
    return false; // shell always connectable
  };

  if (!open) return null;

  return (
    <div className="dialog-overlay" onClick={onClose}>
      <div className="dialog" onClick={(e) => e.stopPropagation()}>
        <h2 className="dialog-title">New Connection</h2>

        {/* Tab bar */}
        <div className="connection-tabs" data-testid="connection-tabs">
          <button
            className={`connection-tab ${activeTab === "serial" ? "active" : ""}`}
            onClick={() => setActiveTab("serial")}
            data-testid="tab-serial"
          >
            <PlugsConnected size={16} />
            <span>Serial</span>
          </button>
          <button
            className={`connection-tab ${activeTab === "ssh" ? "active" : ""}`}
            onClick={() => setActiveTab("ssh")}
            data-testid="tab-ssh"
          >
            <Globe size={16} />
            <span>SSH</span>
          </button>
          <button
            className={`connection-tab ${activeTab === "shell" ? "active" : ""}`}
            onClick={() => setActiveTab("shell")}
            data-testid="tab-shell"
          >
            <Terminal size={16} />
            <span>Shell</span>
          </button>
        </div>

        <div className="dialog-form">
          {/* Serial tab content */}
          {activeTab === "serial" && (
            <>
              {profiles.length > 0 && (
                <div className="form-row" data-testid="profile-selector">
                  <label>Profile</label>
                  <select
                    value={selectedProfile}
                    onChange={(e) => handleProfileSelect(e.target.value)}
                    className="form-select"
                    data-testid="profile-select"
                  >
                    <option value="">Select a profile...</option>
                    {profiles.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} ({p.port} @ {p.baud_rate})
                      </option>
                    ))}
                  </select>
                </div>
              )}

              <div className="form-row">
                <label>Port</label>
                <div className="port-row">
                  <select
                    value={selectedPort}
                    onChange={(e) => setSelectedPort(e.target.value)}
                    className="form-select port-select"
                  >
                    <option value="">Select port...</option>
                    {ports.map((p) => (
                      <option key={p.path} value={p.path}>
                        {p.description
                          ? `${p.path} \u2014 ${p.description}`
                          : p.path}
                      </option>
                    ))}
                  </select>
                  <button
                    className="icon-button"
                    onClick={refreshPorts}
                    title="Refresh ports"
                  >
                    <ArrowClockwise size={16} />
                  </button>
                </div>
              </div>

              <div className="form-row">
                <label>Baud Rate</label>
                <select
                  value={baudRate}
                  onChange={(e) => setBaudRate(Number(e.target.value))}
                  className="form-select"
                >
                  {BAUD_RATES.map((rate) => (
                    <option key={rate} value={rate}>
                      {rate}
                    </option>
                  ))}
                </select>
              </div>

              <div className="form-row">
                <label>Data Bits</label>
                <select
                  value={dataBits}
                  onChange={(e) => setDataBits(Number(e.target.value))}
                  className="form-select"
                >
                  {[5, 6, 7, 8].map((v) => (
                    <option key={v} value={v}>
                      {v}
                    </option>
                  ))}
                </select>
              </div>

              <div className="form-row">
                <label>Stop Bits</label>
                <select
                  value={stopBits}
                  onChange={(e) => setStopBits(Number(e.target.value))}
                  className="form-select"
                >
                  {[1, 2].map((v) => (
                    <option key={v} value={v}>
                      {v}
                    </option>
                  ))}
                </select>
              </div>

              <div className="form-row">
                <label>Parity</label>
                <select
                  value={parity}
                  onChange={(e) => setParity(e.target.value)}
                  className="form-select"
                >
                  <option value="none">None</option>
                  <option value="odd">Odd</option>
                  <option value="even">Even</option>
                </select>
              </div>

              <div className="form-row">
                <label>Flow Control</label>
                <select
                  value={flowControl}
                  onChange={(e) => setFlowControl(e.target.value)}
                  className="form-select"
                >
                  <option value="none">None</option>
                  <option value="rtscts">RTS/CTS</option>
                  <option value="xonxoff">XON/XOFF</option>
                </select>
              </div>
            </>
          )}

          {/* SSH tab content */}
          {activeTab === "ssh" && (
            <>
              <div className="form-row">
                <label>Host</label>
                <input
                  type="text"
                  className="form-input"
                  value={sshHost}
                  onChange={(e) => setSshHost(e.target.value)}
                  placeholder="hostname or IP address"
                  data-testid="ssh-host"
                  autoFocus
                />
              </div>

              <div className="form-row">
                <label>Port</label>
                <input
                  type="number"
                  className="form-input"
                  value={sshPort}
                  onChange={(e) => setSshPort(Number(e.target.value))}
                  min={1}
                  max={65535}
                  data-testid="ssh-port"
                />
              </div>

              <div className="form-row">
                <label>Username</label>
                <input
                  type="text"
                  className="form-input"
                  value={sshUsername}
                  onChange={(e) => setSshUsername(e.target.value)}
                  placeholder="username"
                  data-testid="ssh-username"
                />
              </div>

              <div className="form-row">
                <label>Identity File</label>
                <input
                  type="text"
                  className="form-input"
                  value={sshIdentityFile}
                  onChange={(e) => setSshIdentityFile(e.target.value)}
                  placeholder="(optional) ~/.ssh/id_rsa"
                  data-testid="ssh-identity-file"
                />
              </div>
            </>
          )}

          {/* Shell tab content */}
          {activeTab === "shell" && (
            <div className="shell-tab-content" data-testid="shell-tab-content">
              <p className="shell-description">
                Opens a local shell session using your default shell ($SHELL).
              </p>
            </div>
          )}
        </div>

        {/* Save as profile — serial only */}
        {activeTab === "serial" && showSaveProfile && (
          <div className="profile-save-inline" data-testid="save-profile-form">
            <input
              type="text"
              className="form-input"
              placeholder="Profile name..."
              value={saveProfileName}
              onChange={(e) => setSaveProfileName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleSaveAsProfile();
              }}
              data-testid="save-profile-name"
              autoFocus
            />
            <button
              className="btn btn-connect"
              onClick={handleSaveAsProfile}
              disabled={!saveProfileName.trim()}
            >
              Save
            </button>
            <button
              className="btn btn-cancel"
              onClick={() => setShowSaveProfile(false)}
            >
              Cancel
            </button>
          </div>
        )}

        <div className="dialog-buttons">
          {activeTab === "serial" && (
            <button
              className="btn btn-save-as"
              onClick={() => setShowSaveProfile(!showSaveProfile)}
              disabled={!selectedPort}
              title="Save current settings as a profile"
              data-testid="save-as-profile-btn"
            >
              <FloppyDisk size={14} />
              Save as Profile
            </button>
          )}
          <div style={{ flex: 1 }} />
          <button className="btn btn-cancel" onClick={onClose}>
            Cancel
          </button>
          <button
            className="btn btn-connect"
            onClick={handleConnect}
            disabled={isConnectDisabled()}
            data-testid="connect-btn"
          >
            Connect
          </button>
        </div>
      </div>
    </div>
  );
}

export default ConnectionDialog;
