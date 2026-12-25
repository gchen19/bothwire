import { useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ArrowUp, ArrowDown, File, Folder } from "@phosphor-icons/react";
import useModalDialog from "../hooks/useModalDialog";

type Protocol = "xmodem" | "ymodem" | "zmodem";
type Direction = "send" | "receive";

interface TransferDialogProps {
  open: boolean;
  onClose: () => void;
  /** The session to transfer over. */
  sessionId?: string | null;
}

/**
 * Lets the user start an XMODEM/YMODEM/ZMODEM file transfer over a
 * serial session. For "send" the user picks a file; for "receive" a destination
 * directory. Progress is shown by the separate `<TransferProgress>` overlay,
 * which listens for the `transfer-progress` events emitted by the backend.
 */
export default function TransferDialog({ open, onClose, sessionId }: TransferDialogProps) {
  const { t } = useTranslation();
  const [protocol, setProtocol] = useState<Protocol>("xmodem");
  const [direction, setDirection] = useState<Direction>("send");
  const [path, setPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const dialog = useModalDialog(open, onClose);
  const titleId = useId();
  const protocolId = useId();

  if (!open) return null;

  const choosePath = async () => {
    setError(null);
    try {
      const { open: openDialog } = await import("@tauri-apps/plugin-dialog");
      const selected = await openDialog({
        multiple: false,
        directory: direction === "receive",
        title:
          direction === "send"
            ? t("transferDialog.chooseFile")
            : t("transferDialog.chooseFolder"),
      });
      if (typeof selected === "string") {
        setPath(selected);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const handleStart = async () => {
    if (!path) return;
    setError(null);
    try {
      await invoke("transfer_start", { protocol, direction, path, sessionId });
      onClose();
    } catch (e) {
      setError(String(e));
    }
  };

  // Switching direction invalidates a previously-picked file/folder.
  const handleDirection = (next: Direction) => {
    if (next !== direction) {
      setDirection(next);
      setPath(null);
    }
  };

  return (
    <div className="dialog-overlay" onClick={onClose}>
      <div
        className="dialog"
        onClick={(e) => e.stopPropagation()}
        data-testid="transfer-dialog"
        style={{ maxWidth: 420 }}
        {...dialog}
        aria-labelledby={titleId}
      >
        <h2 className="dialog-title" id={titleId}>{t("transferDialog.title")}</h2>

        <div className="dialog-form">
          <div className="form-row">
            <label htmlFor={protocolId}>{t("transferDialog.protocol")}</label>
            <select
              id={protocolId}
              value={protocol}
              onChange={(e) => setProtocol(e.target.value as Protocol)}
              data-testid="transfer-protocol"
              style={{ background: "var(--surface-5)" }}
            >
              <option value="xmodem">XMODEM</option>
              <option value="ymodem">YMODEM</option>
              <option value="zmodem">ZMODEM</option>
            </select>
          </div>

          <div className="form-row">
            {/* Kept a <label> for the shared `.form-row label` styling; it names
                the button group below rather than a single control. */}
            <label id={`${titleId}-direction`}>{t("transferDialog.direction")}</label>
            {/* Two mutually exclusive toggles: `aria-pressed` says which is on,
                which was previously only the button's fill colour (gh #322). */}
            <div
              style={{ display: "flex", gap: 8 }}
              role="group"
              aria-labelledby={`${titleId}-direction`}
            >
              <button
                type="button"
                className={`btn ${direction === "send" ? "btn-connect" : "btn-cancel"}`}
                onClick={() => handleDirection("send")}
                aria-pressed={direction === "send"}
                data-testid="transfer-direction-send"
              >
                <ArrowUp size={14} /> {t("transferDialog.send")}
              </button>
              <button
                type="button"
                className={`btn ${direction === "receive" ? "btn-connect" : "btn-cancel"}`}
                onClick={() => handleDirection("receive")}
                aria-pressed={direction === "receive"}
                data-testid="transfer-direction-receive"
              >
                <ArrowDown size={14} /> {t("transferDialog.receive")}
              </button>
            </div>
          </div>

          <div className="form-row">
            <label>
              {direction === "send"
                ? t("transferDialog.file")
                : t("transferDialog.destination")}
            </label>
            <button
              type="button"
              className="btn btn-save-as"
              onClick={choosePath}
              data-testid="transfer-choose-path"
            >
              {direction === "send" ? <File size={14} /> : <Folder size={14} />}
              {direction === "send"
                ? t("transferDialog.chooseFile")
                : t("transferDialog.chooseFolder")}
            </button>
          </div>

          {path && (
            <div
              className="form-row"
              data-testid="transfer-path"
              style={{
                color: "var(--fg)",
                fontSize: 12,
                wordBreak: "break-all",
              }}
            >
              {path}
            </div>
          )}

          {error && (
            <div
              data-testid="transfer-error"
              style={{ color: "var(--err-text)", fontSize: 12 }}
            >
              {error}
            </div>
          )}
        </div>

        <div className="dialog-buttons">
          <div style={{ flex: 1 }} />
          <button className="btn btn-cancel" onClick={onClose}>
            {t("common.cancel")}
          </button>
          <button
            className="btn btn-connect"
            onClick={handleStart}
            disabled={!path}
            data-testid="transfer-start"
          >
            {t("transferDialog.start")}
          </button>
        </div>
      </div>
    </div>
  );
}
