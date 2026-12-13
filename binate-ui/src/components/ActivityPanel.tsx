import { useCallback, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ClockCounterClockwise, DownloadSimple, X } from "@phosphor-icons/react";
import useActivityLog from "../hooks/useActivityLog";
import { formatActivityTime } from "./ActivityFeed";

/**
 * Who has been driving this session, and what they did (gh #230).
 *
 * The backend has recorded this per session since gh #221 and emits
 * `session-activity` on every change, but only `ExternalSessionPane` rendered
 * it — so the feature was visible for sessions another *process* owned and
 * invisible for the ones this app is driving, which is backwards from where a
 * user is most likely to be looking.
 *
 * Two scopes. **This session** answers "who else is touching the port I am on";
 * **All sessions** is the walk-up-to-the-machine view, one interleaved
 * timeline. The global feed is assembled by the backend rather than by
 * accumulating events here, because only it can see every ring at once — a
 * frontend-accumulated feed would start empty and lose everything from before
 * the window opened.
 */
export default function ActivityPanel({
  sessionId,
  onClose,
}: {
  sessionId: string | null;
  onClose?: () => void;
}) {
  const { t } = useTranslation();
  const [allSessions, setAllSessions] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  const scope = allSessions ? "all" : sessionId;
  const { entries, error } = useActivityLog(scope);

  // Newest last, like a log rather than a feed — the pane reads top to bottom
  // and the interesting end is where the eye already is.
  const rows = useMemo(() => entries, [entries]);

  const handleExport = useCallback(async () => {
    setSaveError(null);
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const chosen = await save({
        defaultPath: allSessions ? "activity-all.log" : "activity.log",
        filters: [{ name: "Log", extensions: ["log", "txt"] }],
      });
      if (!chosen || typeof chosen !== "string") return;
      await invoke("save_activity_report", {
        path: chosen,
        title: allSessions ? t("activity.allSessions") : (sessionId ?? ""),
        // What the user is looking at, not a re-read: the panel may be scoped
        // to one session or to all of them, and the visible list is what they
        // mean to save.
        entries: rows.map((e) => ({
          timestamp: e.timestamp,
          action: e.action,
          client: e.client,
          detail: e.detail ?? null,
          ok: e.ok,
          sessionLabel: e.session_label ?? null,
        })),
        includeHtml: true,
      });
    } catch (e) {
      // Surface it. A console-only failure is how a dead button survives
      // (gh #265).
      setSaveError(String(e));
    }
  }, [allSessions, rows, sessionId, t]);

  return (
    <div className="activity-panel" data-testid="activity-panel">
      <div className="activity-panel-toolbar">
        <div className="activity-panel-toolbar-left">
          <ClockCounterClockwise size={14} className="activity-panel-icon" />
          <span className="activity-panel-title">{t("activity.title")}</span>
        </div>
        <div className="activity-panel-toolbar-right">
          <label className="activity-scope">
            <input
              type="checkbox"
              checked={allSessions}
              onChange={(e) => setAllSessions(e.target.checked)}
              data-testid="activity-scope-all"
            />
            <span>{t("activity.allSessions")}</span>
          </label>
          <button
            className="activity-panel-btn"
            onClick={handleExport}
            disabled={rows.length === 0}
            title={t("activity.export")}
            aria-label={t("activity.export")}
            data-testid="activity-export"
          >
            <DownloadSimple size={13} />
          </button>
          {onClose && (
            <button
              className="activity-panel-btn"
              onClick={onClose}
              title={t("activity.close")}
              aria-label={t("activity.close")}
              data-testid="activity-close"
            >
              <X size={13} />
            </button>
          )}
        </div>
      </div>

      {(error || saveError) && (
        <div className="activity-panel-error" data-testid="activity-error">
          {saveError ?? error}
        </div>
      )}

      {rows.length === 0 ? (
        <div className="activity-empty" data-testid="activity-panel-empty">
          {allSessions ? t("activity.emptyAll") : t("activity.empty")}
        </div>
      ) : (
        <ul className="activity-entries" data-testid="activity-panel-entries">
          {rows.map((entry, i) => (
            <li
              key={`${entry.timestamp}-${i}`}
              className={`activity-entry ${entry.ok ? "" : "failed"}`}
              data-testid="activity-panel-entry"
              data-ok={entry.ok ? "true" : "false"}
            >
              <span className="activity-time">{formatActivityTime(entry.timestamp)}</span>
              {allSessions && entry.session_label && (
                <span className="activity-session" data-testid="activity-entry-session">
                  {entry.session_label}
                </span>
              )}
              <span className="activity-client">{entry.client}</span>
              <span className="activity-action">{entry.action}</span>
              {entry.detail && <span className="activity-detail">{entry.detail}</span>}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
