import { useState, useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ArrowUp, ArrowDown, X, Check, Warning, Prohibit, Question } from "@phosphor-icons/react";

interface TransferProgressData {
  protocol: string;
  direction: string;
  state: { status: string; message?: string };
  bytes_transferred: number;
  total_bytes: number | null;
  block_number: number;
  total_blocks: number | null;
  file_name: string | null;
  more_files: boolean;
}

interface TransferProgressProps {
  onClose?: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function protocolLabel(protocol: string): string {
  switch (protocol) {
    case "xmodem":
      return "XMODEM";
    case "ymodem":
      return "YMODEM";
    case "zmodem":
      return "ZMODEM";
    default:
      return protocol.toUpperCase();
  }
}

export default function TransferProgress({ onClose }: TransferProgressProps) {
  const { t } = useTranslation();
  const [progress, setProgress] = useState<TransferProgressData | null>(null);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    const unlisten = listen<TransferProgressData>(
      "transfer-progress",
      (event) => {
        setProgress(event.payload);
        setVisible(true);
      }
    );

    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  // Auto-dismiss, unless there is something to read.
  useEffect(() => {
    if (
      progress &&
      ((progress.state.status === "Complete" && !progress.more_files) ||
        progress.state.status === "Cancelled")
    ) {
      const timer = setTimeout(() => {
        setVisible(false);
      }, 3000);
      return () => clearTimeout(timer);
    }
  }, [progress?.state.status, progress?.more_files]);

  const handleCancel = async () => {
    try {
      await invoke("transfer_cancel");
    } catch (e) {
      console.error("Failed to cancel transfer:", e);
    }
  };

  const handleClose = () => {
    setVisible(false);
    onClose?.();
  };

  if (!visible || !progress) return null;

  const isActive = progress.state.status === "InProgress";
  const isComplete = progress.state.status === "Complete";
  const isFailed = progress.state.status === "Failed";
  // The device has every block, but did not confirm the end (gh #412).
  const isUnconfirmed = progress.state.status === "Unconfirmed";
  // Cancelled is its own outcome, not a variant of failed (gh #279). The check
  // was written here and never wired up, so cancelling a transfer left the
  // dialog showing whatever the not-active / not-complete / not-failed branch
  // happened to be — a stalled progress bar with no explanation.
  const isCancelled = progress.state.status === "Cancelled";
  const isFinished = isComplete || isUnconfirmed || isFailed || isCancelled;

  const percent =
    progress.total_bytes && progress.total_bytes > 0
      ? Math.min(
          100,
          (progress.bytes_transferred / progress.total_bytes) * 100
        )
      : progress.total_blocks && progress.total_blocks > 0
        ? Math.min(
            100,
            (progress.block_number / progress.total_blocks) * 100
          )
        : 0;

  const isSend = progress.direction === "send";
  const title = `${protocolLabel(progress.protocol)} ${
    isSend ? t("transferProgress.send") : t("transferProgress.receive")
  }`;

  const directionIcon = isSend ? (
    <ArrowUp size={16} weight="bold" />
  ) : (
    <ArrowDown size={16} weight="bold" />
  );

  // Cancelled reads as "you stopped this", not "this went wrong": a neutral
  // prohibition mark in muted grey rather than the error warning triangle.
  const statusIcon = isComplete ? (
    <Check size={16} weight="bold" style={{ color: "var(--xfer-ok)" }} />
  ) : isUnconfirmed ? (
    <Question
      size={16}
      weight="bold"
      style={{ color: "var(--warn)" }}
      data-testid="transfer-unconfirmed-icon"
    />
  ) : isFailed ? (
    <Warning size={16} weight="bold" style={{ color: "var(--xfer-err)" }} />
  ) : isCancelled ? (
    <Prohibit
      size={16}
      weight="bold"
      style={{ color: "var(--fg-muted)" }}
      data-testid="transfer-cancelled-icon"
    />
  ) : null;

  return (
    <div
      style={{
        position: "absolute",
        top: "50%",
        left: "50%",
        transform: "translate(-50%, -50%)",
        background: "var(--surface-4)",
        border: "1px solid var(--border-strong)",
        borderRadius: "8px",
        padding: "16px 20px",
        minWidth: "320px",
        maxWidth: "420px",
        zIndex: 1000,
        boxShadow: "0 4px 16px var(--shadow-modal)",
        color: "var(--fg)",
        fontFamily: "system-ui, -apple-system, sans-serif",
        fontSize: "13px",
      }}
      data-testid="transfer-progress"
    >
      {/* Header */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          marginBottom: "12px",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
          {directionIcon}
          <span style={{ fontWeight: 600 }}>{title}</span>
          {statusIcon}
        </div>
        {isFinished && (
          <button
            onClick={handleClose}
            style={{
              background: "none",
              border: "none",
              color: "var(--fg-muted)",
              cursor: "pointer",
              padding: "2px",
            }}
            aria-label={t("common.close")}
          >
            <X size={16} />
          </button>
        )}
      </div>

      {/* File name */}
      {progress.file_name && (
        <div
          style={{
            marginBottom: "8px",
            color: "var(--fg)",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {progress.file_name}
        </div>
      )}

      {/* Progress bar */}
      <div
        style={{
          background: "var(--surface-1)",
          borderRadius: "4px",
          height: "8px",
          marginBottom: "8px",
          overflow: "hidden",
        }}
        role="progressbar"
        aria-label={title}
        aria-valuenow={Math.round(percent)}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <div
          style={{
            background: isComplete
              ? "var(--xfer-ok)"
              : isUnconfirmed
                ? "var(--warn)"
                : isFailed
                  ? "var(--xfer-err)"
                  : isCancelled
                    ? "var(--fg-disabled)"
                    : "var(--xfer-info)",
            height: "100%",
            width: `${percent}%`,
            transition: "width 0.2s ease",
            borderRadius: "4px",
          }}
        />
      </div>

      {/* Stats */}
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          color: "var(--fg-muted)",
          fontSize: "12px",
          marginBottom: isActive ? "12px" : "0",
        }}
      >
        <span>{formatBytes(progress.bytes_transferred)}</span>
        <span>
          {progress.total_blocks
            ? t("transferProgress.blockOf", { n: progress.block_number, m: progress.total_blocks })
            : progress.block_number > 0
              ? t("transferProgress.block", { n: progress.block_number })
              : `${Math.round(percent)}%`}
        </span>
      </div>

      {/* Why it ended. A cancelled transfer says so in its own words — the
          backend has no message for it, because nothing went wrong. Always there, so
          that a screen reader announces what appears in it. */}
      <div role="status">
        {isFailed && progress.state.message && (
          <div
            style={{
              color: "var(--xfer-err)",
              fontSize: "12px",
              marginTop: "8px",
            }}
            data-testid="transfer-error-message"
          >
            {progress.state.message}
          </div>
        )}
        {isUnconfirmed && (
          <div
            style={{
              color: "var(--warn)",
              fontSize: "12px",
              marginTop: "8px",
            }}
            data-testid="transfer-unconfirmed-message"
          >
            <div style={{ fontWeight: 600 }}>{t("transferProgress.unconfirmed")}</div>
            <div style={{ color: "var(--fg-muted)", marginTop: "4px" }}>
              {t("transferProgress.unconfirmedHint")}
            </div>
          </div>
        )}
        {isComplete && progress.more_files && (
          <div
            style={{
              color: "var(--fg)",
              fontSize: "12px",
              marginTop: "8px",
            }}
            data-testid="transfer-more-files"
          >
            {t("transferProgress.moreFiles")}
          </div>
        )}
        {isCancelled && (
          <div
            style={{
              color: "var(--fg-muted)",
              fontSize: "12px",
              marginTop: "8px",
            }}
            data-testid="transfer-cancelled-message"
          >
            {isSend
              ? t("transferProgress.cancelled", {
                  bytes: formatBytes(progress.bytes_transferred),
                })
              : t("transferProgress.cancelledReceive")}
          </div>
        )}
      </div>

      {/* Cancel button */}
      {isActive && (
        <button
          onClick={handleCancel}
          data-testid="transfer-cancel"
          style={{
            width: "100%",
            padding: "6px 12px",
            background: "var(--border)",
            border: "1px solid var(--fg-disabled)",
            borderRadius: "4px",
            color: "var(--fg)",
            cursor: "pointer",
            fontSize: "12px",
          }}
        >
          {t("common.cancel")}
        </button>
      )}
    </div>
  );
}
