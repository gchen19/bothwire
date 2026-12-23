import { useState, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { Lock, LockOpen, Warning, PaperPlaneRight } from "@phosphor-icons/react";
import type { SessionInfo } from "./Sidebar";

/**
 * Taking control of a session another process owns (gh #220).
 *
 * The pane is read-only until the user says otherwise, and this is where they
 * say it. That is not ceremony: the port belongs to something else — a test
 * rig mid-run, an agent mid-`wait_for` — and a stray keystroke in a monitoring
 * view could land bytes on a device in the middle of someone's sequence.
 *
 * Two guards beyond the arming click:
 *
 *  * If the session reports an **active script run**, sending is refused until
 *    the user confirms explicitly — the one case where "are you sure" earns its
 *    place, because the damage is invisible from here.
 *  * **Ending** the session is a separate, differently-labelled action behind
 *    its own confirmation. Closing an external row in the sidebar never does
 *    this; only this button does.
 */
export default function ExternalSessionControls({ session }: { session: SessionInfo }) {
  const { t } = useTranslation();
  const [armed, setArmed] = useState(false);
  const [text, setText] = useState("");
  const [asHex, setAsHex] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmingRun, setConfirmingRun] = useState(false);
  const [confirmingEnd, setConfirmingEnd] = useState(false);

  const report = useCallback((result: { ok: boolean; error?: string | null }, okMessage: string) => {
    if (result.ok) {
      setStatus(okMessage);
      setError(null);
    } else {
      setError(result.error || t("externalSession.controlFailed"));
      setStatus(null);
    }
  }, [t]);

  const doSend = useCallback(async () => {
    if (!text) return;
    try {
      const result = await invoke<{ ok: boolean; error?: string | null }>(
        "external_session_send",
        { sessionId: session.id, data: text, hex: asHex }
      );
      report(result, t("externalSession.sent"));
      if (result.ok) setText("");
    } catch (e) {
      setError(String(e));
      setStatus(null);
    }
    setConfirmingRun(false);
  }, [asHex, report, session.id, t, text]);

  const handleSend = useCallback(() => {
    // Writing into a session that a script is driving is the case worth
    // interrupting for — the run's own sequence is invisible from here.
    if (session.runActive && !confirmingRun) {
      setConfirmingRun(true);
      return;
    }
    void doSend();
  }, [confirmingRun, doSend, session.runActive]);

  const handleBreak = useCallback(async () => {
    try {
      const result = await invoke<{ ok: boolean; error?: string | null }>(
        "external_session_break",
        { sessionId: session.id }
      );
      report(result, t("externalSession.breakSent"));
    } catch (e) {
      setError(String(e));
      setStatus(null);
    }
  }, [report, session.id, t]);

  const handleEnd = useCallback(async () => {
    try {
      const result = await invoke<{ ok: boolean; error?: string | null }>(
        "external_session_shutdown",
        { sessionId: session.id }
      );
      report(result, t("externalSession.ended"));
    } catch (e) {
      setError(String(e));
      setStatus(null);
    }
    setConfirmingEnd(false);
  }, [report, session.id, t]);

  if (!armed) {
    return (
      <div className="external-session-controls" data-testid="external-session-controls">
        <button
          className="external-take-control"
          data-testid="external-take-control"
          onClick={() => setArmed(true)}
        >
          <LockOpen size={14} />
          {t("externalSession.takeControl")}
        </button>
        <span className="external-controls-hint">{t("externalSession.takeControlHint")}</span>
      </div>
    );
  }

  return (
    <div className="external-session-controls armed" data-testid="external-session-controls">
      <div className="external-controls-row">
        <button
          className="external-release-control"
          data-testid="external-release-control"
          onClick={() => {
            setArmed(false);
            setConfirmingRun(false);
            setConfirmingEnd(false);
          }}
          title={t("externalSession.releaseControlHint")}
        >
          <Lock size={14} />
          {t("externalSession.releaseControl")}
        </button>
        <span className="external-controls-hint">{t("externalSession.controlledHint")}</span>
      </div>

      {session.runActive && (
        <div className="external-session-warning" data-testid="external-run-active">
          <Warning size={16} weight="fill" />
          <span>{t("externalSession.runActiveHint")}</span>
        </div>
      )}

      <div className="external-controls-row">
        <input
          className="external-send-input"
          data-testid="external-send-input"
          value={text}
          placeholder={
            asHex ? t("externalSession.sendHexPlaceholder") : t("externalSession.sendPlaceholder")
          }
          onChange={(e) => {
            setText(e.target.value);
            setConfirmingRun(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") handleSend();
          }}
        />
        <label className="external-send-hex">
          <input
            type="checkbox"
            checked={asHex}
            data-testid="external-send-hex"
            onChange={(e) => setAsHex(e.target.checked)}
          />
          {t("externalSession.asHex")}
        </label>
        <button data-testid="external-send" onClick={handleSend} disabled={!text}>
          <PaperPlaneRight size={14} />
          {confirmingRun ? t("externalSession.sendAnyway") : t("externalSession.send")}
        </button>
        <button data-testid="external-break" onClick={handleBreak}>
          {t("externalSession.sendBreak")}
        </button>
      </div>

      <div className="external-controls-row">
        {confirmingEnd ? (
          <>
            <button
              className="external-end-confirm"
              data-testid="external-end-confirm"
              onClick={handleEnd}
            >
              {t("externalSession.endConfirm")}
            </button>
            <button data-testid="external-end-cancel" onClick={() => setConfirmingEnd(false)}>
              {t("common.cancel")}
            </button>
            <span className="external-controls-hint">{t("externalSession.endWarning")}</span>
          </>
        ) : (
          <button
            className="external-end-session"
            data-testid="external-end-session"
            onClick={() => setConfirmingEnd(true)}
          >
            {t("externalSession.endSession")}
          </button>
        )}
      </div>

      {status && (
        <div className="external-controls-status" data-testid="external-controls-status">
          {status}
        </div>
      )}
      {error && (
        <div className="external-controls-error" data-testid="external-controls-error">
          {error}
        </div>
      )}
    </div>
  );
}
