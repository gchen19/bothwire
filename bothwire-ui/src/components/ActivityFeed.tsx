import { useTranslation } from "react-i18next";
import { ClockCounterClockwise } from "@phosphor-icons/react";

/** One recorded thing that happened to a session (gh #221). */
export interface ActivityEntry {
  timestamp: number;
  action: string;
  client: string;
  detail?: string | null;
  ok: boolean;
}

/** `12:03:11` — the date is almost never the question; the time is. */
export function formatActivityTime(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

/**
 * Recent activity on a session: who attached, who wrote, what failed.
 *
 * Newest last, like a log rather than a feed — the pane is read top-to-bottom
 * and the interesting end is where your eye already is after the stream above.
 */
export default function ActivityFeed({
  entries,
  emptyHint,
}: {
  entries: ActivityEntry[];
  emptyHint?: string;
}) {
  const { t } = useTranslation();

  return (
    <div className="activity-feed" data-testid="activity-feed">
      <div className="activity-feed-header">
        <ClockCounterClockwise size={14} />
        <span>{t("activity.title")}</span>
      </div>
      {entries.length === 0 ? (
        <div className="activity-empty">{emptyHint ?? t("activity.empty")}</div>
      ) : (
        <ul className="activity-entries">
          {entries.map((entry, i) => (
            <li
              key={`${entry.timestamp}-${i}`}
              className={`activity-entry ${entry.ok ? "" : "failed"}`}
              data-testid="activity-entry"
              data-ok={entry.ok ? "true" : "false"}
            >
              <span className="activity-time">{formatActivityTime(entry.timestamp)}</span>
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
