import { useState, useEffect, useCallback, useId, useRef } from "react";
import useModalDialog from "../hooks/useModalDialog";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import {
  FloppyDisk,
  Trash,
  PlugsConnected,
  Pencil,
  MagnifyingGlass,
  X,
} from "@phosphor-icons/react";
import type { ConnectionConfig } from "./ConnectionDialog";

export interface ConnectionProfile {
  id: string;
  name: string;
  port: string;
  baud_rate: number;
  data_bits: number;
  stop_bits: number;
  parity: string;
  flow_control: string;
  last_used: string | null;
}

/** The config `handleConnect` takes to open a profile's port. */
export function configFromProfile(p: ConnectionProfile): ConnectionConfig {
  return {
    type: "serial",
    port: p.port,
    baud: p.baud_rate,
    dataBits: p.data_bits,
    stopBits: p.stop_bits,
    parity: p.parity,
    flowControl: p.flow_control,
    host: "",
    sshPort: 22,
    username: "",
    identityFile: "",
  };
}

/** The settings a new profile is saved from. */
export interface ProfileSettings {
  port: string;
  baud: number;
  dataBits: number;
  stopBits: number;
  parity: string;
  flowControl: string;
}

interface ProfileManagerProps {
  open: boolean;
  onClose: () => void;
  onConnect: (profile: ConnectionProfile) => void;
  /**
   * Open with the save form showing, for "Save as Profile" on a session
   * (gh #340). Needs `currentSettings`; without them there is nothing to save.
   */
  startSaving?: boolean;
  /** Current connection settings to pre-fill when saving */
  currentSettings?: ProfileSettings;
}

function ProfileManager({
  open,
  onClose,
  onConnect,
  startSaving = false,
  currentSettings,
}: ProfileManagerProps) {
  const { t } = useTranslation();
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [search, setSearch] = useState("");
  const [editingProfile, setEditingProfile] = useState<ConnectionProfile | null>(
    null
  );
  const [deleteConfirm, setDeleteConfirm] = useState<string | null>(null);

  // Save current form state
  const [saveName, setSaveName] = useState("");
  const [showSaveForm, setShowSaveForm] = useState(false);
  const dialog = useModalDialog(open, onClose);
  const titleId = useId();
  // A delete's confirmation replaces the Delete button that had focus, so
  // focus moves to its No — the safe answer, so Enter twice doesn't delete.
  const keepRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (deleteConfirm) keepRef.current?.focus();
  }, [deleteConfirm]);

  const loadProfiles = useCallback(async () => {
    try {
      const result = await invoke<ConnectionProfile[]>("profile_list");
      setProfiles(result);
    } catch (e) {
      console.error("Failed to load profiles:", e);
    }
  }, []);

  useEffect(() => {
    if (open) {
      loadProfiles();
      setSearch("");
      setDeleteConfirm(null);
      setShowSaveForm(startSaving && Boolean(currentSettings));
      setEditingProfile(null);
    }
  }, [open, loadProfiles, startSaving, currentSettings]);

  const filteredProfiles = profiles.filter(
    (p) =>
      p.name.toLowerCase().includes(search.toLowerCase()) ||
      p.port.toLowerCase().includes(search.toLowerCase())
  );

  const handleSaveProfile = async () => {
    if (!saveName.trim() || !currentSettings) return;

    const profile: ConnectionProfile = {
      id: crypto.randomUUID(),
      name: saveName.trim(),
      port: currentSettings.port,
      baud_rate: currentSettings.baud,
      data_bits: currentSettings.dataBits,
      stop_bits: currentSettings.stopBits,
      parity: currentSettings.parity,
      flow_control: currentSettings.flowControl,
      last_used: null,
    };

    try {
      await invoke("profile_save", { profile });
      await loadProfiles();
      setSaveName("");
      setShowSaveForm(false);
    } catch (e) {
      console.error("Failed to save profile:", e);
    }
  };

  const handleUpdateProfile = async (profile: ConnectionProfile) => {
    try {
      await invoke("profile_save", { profile });
      await loadProfiles();
      setEditingProfile(null);
    } catch (e) {
      console.error("Failed to update profile:", e);
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await invoke("profile_delete", { id });
      await loadProfiles();
      setDeleteConfirm(null);
    } catch (e) {
      console.error("Failed to delete profile:", e);
    }
  };

  const handleConnect = async (profile: ConnectionProfile) => {
    try {
      const updated = await invoke<ConnectionProfile>("profile_connect", {
        id: profile.id,
      });
      onConnect(updated);
    } catch (e) {
      console.error("Failed to connect profile:", e);
    }
  };

  const formatLastUsed = (ts: string | null): string => {
    if (!ts) return t("profileManager.never");
    try {
      const date = new Date(ts);
      return date.toLocaleDateString(undefined, {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return t("profileManager.unknown");
    }
  };

  if (!open) return null;

  return (
    <div className="dialog-overlay" onClick={onClose}>
      <div
        className="profile-manager-dialog"
        onClick={(e) => e.stopPropagation()}
        data-testid="profile-manager"
        {...dialog}
        aria-labelledby={titleId}
      >
        <div className="profile-manager-header">
          <h2 className="dialog-title" id={titleId}>{t("profileManager.title")}</h2>
          <button
            className="icon-button"
            onClick={onClose}
            title={t("common.close")}
            aria-label={t("common.close")}
          >
            <X size={18} />
          </button>
        </div>

        <div className="profile-manager-toolbar">
          <div className="profile-search-wrapper">
            <MagnifyingGlass
              size={14}
              className="profile-search-icon"
            />
            <input
              type="text"
              className="form-input profile-search"
              placeholder={t("profileManager.searchPlaceholder")}
              aria-label={t("profileManager.search")}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              data-testid="profile-search"
            />
          </div>
          <button
            className="btn btn-save-profile"
            onClick={() => {
              setShowSaveForm(!showSaveForm);
              setEditingProfile(null);
            }}
            disabled={!currentSettings}
            title={t("profileManager.saveCurrentTitle")}
            data-testid="save-current-btn"
          >
            <FloppyDisk size={14} />
            <span>{t("profileManager.saveCurrent")}</span>
          </button>
        </div>

        {showSaveForm && currentSettings && (
          <div className="profile-save-form" data-testid="save-form">
            <input
              type="text"
              className="form-input"
              placeholder={t("profileManager.profileNamePlaceholder")}
              aria-label={t("profileManager.profileName")}
              value={saveName}
              onChange={(e) => setSaveName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleSaveProfile();
              }}
              data-testid="save-name-input"
              autoFocus
            />
            <div className="profile-save-summary">
              {currentSettings.port} @ {currentSettings.baud} baud
            </div>
            <div className="profile-save-actions">
              <button
                className="btn btn-cancel"
                onClick={() => setShowSaveForm(false)}
              >
                {t("common.cancel")}
              </button>
              <button
                className="btn btn-connect"
                onClick={handleSaveProfile}
                disabled={!saveName.trim()}
                data-testid="confirm-save-btn"
              >
                {t("profileManager.save")}
              </button>
            </div>
          </div>
        )}

        <div className="profile-list" data-testid="profile-list">
          {filteredProfiles.length === 0 ? (
            <div className="profile-list-empty">
              {profiles.length === 0
                ? t("profileManager.noProfiles")
                : t("profileManager.noProfilesMatchSearch")}
            </div>
          ) : (
            filteredProfiles.map((profile) => (
              <div key={profile.id} className="profile-item" data-testid="profile-item">
                {editingProfile?.id === profile.id ? (
                  <ProfileEditForm
                    profile={editingProfile}
                    onChange={setEditingProfile}
                    onSave={() => handleUpdateProfile(editingProfile)}
                    onCancel={() => setEditingProfile(null)}
                  />
                ) : (
                  <>
                    <div className="profile-item-info">
                      <div className="profile-item-name">{profile.name}</div>
                      <div className="profile-item-details">
                        {profile.port} @ {profile.baud_rate} baud |{" "}
                        {profile.data_bits}{profile.parity[0]?.toUpperCase()}
                        {profile.stop_bits}
                      </div>
                      <div className="profile-item-last-used">
                        {t("profileManager.lastUsed", { date: formatLastUsed(profile.last_used) })}
                      </div>
                    </div>
                    <div className="profile-item-actions">
                      <button
                        className="icon-button"
                        onClick={() => handleConnect(profile)}
                        title={t("profileManager.connect")}
                        aria-label={t("profileManager.connect")}
                        data-testid="connect-profile-btn"
                      >
                        <PlugsConnected size={16} />
                      </button>
                      <button
                        className="icon-button"
                        onClick={() => {
                          setEditingProfile({ ...profile });
                          setShowSaveForm(false);
                        }}
                        title={t("profileManager.edit")}
                        aria-label={t("profileManager.edit")}
                        data-testid="edit-profile-btn"
                      >
                        <Pencil size={16} />
                      </button>
                      {deleteConfirm === profile.id ? (
                        <div className="profile-delete-confirm">
                          <span className="profile-delete-text">{t("profileManager.deleteConfirm")}</span>
                          <button
                            className="btn btn-delete-yes"
                            onClick={() => handleDelete(profile.id)}
                            data-testid="confirm-delete-btn"
                          >
                            {t("profileManager.yes")}
                          </button>
                          <button
                            ref={keepRef}
                            className="btn btn-cancel-small"
                            onClick={() => setDeleteConfirm(null)}
                          >
                            {t("profileManager.no")}
                          </button>
                        </div>
                      ) : (
                        <button
                          className="icon-button"
                          onClick={() => setDeleteConfirm(profile.id)}
                          title={t("profileManager.delete")}
                          aria-label={t("profileManager.delete")}
                          data-testid="delete-profile-btn"
                        >
                          <Trash size={16} />
                        </button>
                      )}
                    </div>
                  </>
                )}
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}

const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

function ProfileEditForm({
  profile,
  onChange,
  onSave,
  onCancel,
}: {
  profile: ConnectionProfile;
  onChange: (p: ConnectionProfile) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  // Each label names its control, so the form reads by role and name rather
  // than by position (gh #340 mounted this form for the first time).
  const id = useId();
  // The form replaces the row whose Edit button had focus; give it to Name.
  const nameRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    nameRef.current?.focus();
  }, []);
  return (
    <div className="profile-edit-form" data-testid="profile-edit-form">
      <div className="profile-edit-row">
        <label htmlFor={`${id}-name`}>{t("profileManager.labelName")}</label>
        <input
          id={`${id}-name`}
          ref={nameRef}
          type="text"
          className="form-input"
          value={profile.name}
          onChange={(e) => onChange({ ...profile, name: e.target.value })}
        />
      </div>
      <div className="profile-edit-row">
        <label htmlFor={`${id}-port`}>{t("profileManager.labelPort")}</label>
        <input
          id={`${id}-port`}
          type="text"
          className="form-input"
          value={profile.port}
          onChange={(e) => onChange({ ...profile, port: e.target.value })}
        />
      </div>
      <div className="profile-edit-row-group">
        <div className="profile-edit-row">
          <label htmlFor={`${id}-baud`}>{t("profileManager.labelBaud")}</label>
          <select
            id={`${id}-baud`}
            className="form-select"
            value={profile.baud_rate}
            onChange={(e) =>
              onChange({ ...profile, baud_rate: Number(e.target.value) })
            }
          >
            {BAUD_RATES.map((r) => (
              <option key={r} value={r}>
                {r}
              </option>
            ))}
          </select>
        </div>
        <div className="profile-edit-row">
          <label htmlFor={`${id}-data-bits`}>{t("profileManager.labelDataBits")}</label>
          <select
            id={`${id}-data-bits`}
            className="form-select"
            value={profile.data_bits}
            onChange={(e) =>
              onChange({ ...profile, data_bits: Number(e.target.value) })
            }
          >
            {[5, 6, 7, 8].map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </select>
        </div>
        <div className="profile-edit-row">
          <label htmlFor={`${id}-stop-bits`}>{t("profileManager.labelStopBits")}</label>
          <select
            id={`${id}-stop-bits`}
            className="form-select"
            value={profile.stop_bits}
            onChange={(e) =>
              onChange({ ...profile, stop_bits: Number(e.target.value) })
            }
          >
            {[1, 2].map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </select>
        </div>
      </div>
      <div className="profile-edit-row-group">
        <div className="profile-edit-row">
          <label htmlFor={`${id}-parity`}>{t("profileManager.labelParity")}</label>
          <select
            id={`${id}-parity`}
            className="form-select"
            value={profile.parity}
            onChange={(e) => onChange({ ...profile, parity: e.target.value })}
          >
            <option value="none">{t("profileManager.parityNone")}</option>
            <option value="odd">{t("profileManager.parityOdd")}</option>
            <option value="even">{t("profileManager.parityEven")}</option>
          </select>
        </div>
        <div className="profile-edit-row">
          <label htmlFor={`${id}-flow`}>{t("profileManager.labelFlowControl")}</label>
          <select
            id={`${id}-flow`}
            className="form-select"
            value={profile.flow_control}
            onChange={(e) =>
              onChange({ ...profile, flow_control: e.target.value })
            }
          >
            <option value="none">{t("profileManager.flowNone")}</option>
            <option value="rts_cts">{t("profileManager.flowRtsCts")}</option>
            <option value="xon_xoff">{t("profileManager.flowXonXoff")}</option>
          </select>
        </div>
      </div>
      <div className="profile-edit-actions">
        <button className="btn btn-cancel" onClick={onCancel}>
          {t("common.cancel")}
        </button>
        <button
          className="btn btn-connect"
          onClick={onSave}
          disabled={!profile.name.trim()}
        >
          <FloppyDisk size={14} />
          {t("profileManager.save")}
        </button>
      </div>
    </div>
  );
}

export default ProfileManager;
