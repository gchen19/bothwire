import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  FileCode,
  FolderOpen,
  Play,
  Pause,
  SkipForward,
  Stop,
  Trash,
  FloppyDisk,
  Copy,
  ListBullets,
  Rows,
  Columns,
  Eye,
  EyeSlash,
} from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { highlightPython, PyToken } from "../utils/pythonHighlight";
import BatchScriptList, {
  useBatchState,
  BatchRowStatus,
  BatchScriptEntry,
  BatchOptions,
  scanFolder,
} from "./BatchScriptList";
import ResizableSplitter from "./ResizableSplitter";
import ToolbarOverflow, { ToolbarOverflowRow } from "./ToolbarOverflow";

type LogLevel =
  | "info"
  | "warning"
  | "error"
  | "pass"
  | "fail"
  | "stdout"
  | "stderr";

type LogMessage = {
  runId: string;
  level: LogLevel;
  text: string;
  tsMs: number;
};

type RunState =
  | "idle"
  | "running"
  | "paused"
  | "finished"
  | "failed"
  | "stopped";

type ScriptLogPayload = {
  runId: string;
  level: string;
  text: string;
  tsMs: number;
};

type ScriptStatePayload = {
  runId: string;
  state: string;
  exitCode?: number;
  durationMs?: number;
  breakpointMessage?: string;
};

function toLogLevel(s: string): LogLevel {
  switch (s) {
    case "info":
    case "warning":
    case "error":
    case "pass":
    case "fail":
    case "stdout":
    case "stderr":
      return s;
    default:
      return "info";
  }
}

function toRunState(s: string): RunState {
  switch (s) {
    case "running":
    case "paused":
    case "finished":
    case "failed":
    case "stopped":
      return s;
    default:
      return "idle";
  }
}

function basename(path: string): string {
  const m = path.match(/([^/\\]+)$/);
  return m ? m[1] : path;
}

/**
 * Renders Python source with syntax highlighting and a line-number gutter.
 * The highlighter runs once per source change (memoized). Line count is
 * derived from the source so the gutter always matches the wrapped content.
 */
function PythonSourceView({ source }: { source: string }) {
  const tokens = useMemo<PyToken[]>(() => highlightPython(source), [source]);
  const lineCount = useMemo(() => {
    if (source.length === 0) return 1;
    let n = 1;
    for (let i = 0; i < source.length; i++) {
      if (source.charCodeAt(i) === 10) n++;
    }
    if (source.charCodeAt(source.length - 1) === 10) n--;
    return Math.max(1, n);
  }, [source]);

  const pieces: ReactNode[] = [];
  let cursor = 0;
  tokens.forEach((t, idx) => {
    if (t.start > cursor) {
      pieces.push(source.slice(cursor, t.start));
    }
    pieces.push(
      <span key={idx} className={`py-${t.type}`}>
        {source.slice(t.start, t.end)}
      </span>,
    );
    cursor = t.end;
  });
  if (cursor < source.length) {
    pieces.push(source.slice(cursor));
  }

  const gutterLines: number[] = [];
  for (let i = 1; i <= lineCount; i++) gutterLines.push(i);

  return (
    <div className="script-panel-editor-wrap" data-testid="script-editor-wrap">
      <div className="script-panel-editor-gutter" aria-hidden="true">
        {gutterLines.map((n) => (
          <div key={n} className="gutter-line">
            {n}
          </div>
        ))}
      </div>
      <pre
        className="script-panel-editor script-panel-editor-highlighted"
        data-testid="script-editor"
      >
        {pieces}
      </pre>
    </div>
  );
}

type BatchProgressPayload = {
  runId: string;
  index: number;
  total?: number;
  file: string;
  status: string;
  exitCode?: number;
  durationMs?: number;
};

type BatchFinishedPayload = {
  runId: string;
  passed: number;
  failed: number;
  totalRan: number;
};

function toBatchStatus(s: string): BatchRowStatus {
  switch (s) {
    case "running":
    case "passed":
    case "failed":
    case "skipped":
      return s;
    default:
      return "pending";
  }
}

type LogPosition = "bottom" | "right";

const LS_KEY_LAYOUT = "bothwire.scriptPanel.layout.v1";

interface LayoutPrefs {
  logPosition: LogPosition;
  logCollapsed: boolean;
  showSidebar: boolean;
}

function loadLayoutPrefs(): LayoutPrefs {
  try {
    const raw = localStorage.getItem(LS_KEY_LAYOUT);
    if (!raw) return { logPosition: "bottom", logCollapsed: false, showSidebar: true };
    const parsed = JSON.parse(raw) as Partial<LayoutPrefs>;
    return {
      logPosition: parsed.logPosition === "right" ? "right" : "bottom",
      logCollapsed: !!parsed.logCollapsed,
      showSidebar: parsed.showSidebar !== false,
    };
  } catch {
    return { logPosition: "bottom", logCollapsed: false, showSidebar: true };
  }
}

function saveLayoutPrefs(prefs: LayoutPrefs) {
  try {
    localStorage.setItem(LS_KEY_LAYOUT, JSON.stringify(prefs));
  } catch {
    // localStorage can fail under strict sandboxes — that's fine.
  }
}

interface ScriptPanelProps {
  /** The session on screen, which Run and Run Batch start a script on. */
  sessionId?: string | null;
}

export default function ScriptPanel({ sessionId }: ScriptPanelProps) {
  const { t } = useTranslation();
  const [scriptPath, setScriptPath] = useState<string | null>(null);
  const [source, setSource] = useState<string>("");
  const [messages, setMessages] = useState<LogMessage[]>([]);
  const [runId, setRunId] = useState<string | null>(null);
  // The session the current run is on. Pause, Step and the rest act on it even
  // after the user switches to another.
  const runSession = useRef(sessionId);
  const [runState, setRunState] = useState<RunState>("idle");
  const [autoScroll, setAutoScroll] = useState(true);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [breakpointMessage, setBreakpointMessage] = useState<string | null>(
    null,
  );
  const initialPrefs = useMemo(() => loadLayoutPrefs(), []);
  const [showSidebar, setShowSidebar] = useState(initialPrefs.showSidebar);
  const [logPosition, setLogPosition] = useState<LogPosition>(
    initialPrefs.logPosition,
  );
  const [logCollapsed, setLogCollapsed] = useState(initialPrefs.logCollapsed);
  const batch = useBatchState();
  const [batchSummary, setBatchSummary] = useState<{
    passed: number;
    failed: number;
    total: number;
  } | null>(null);

  // Seed batch state from persisted settings once on mount. Direct setter
  // calls here bypass the persistence wrappers below, avoiding a round-trip.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const s = await invoke<{
          batch_folder_path: string | null;
          batch_stop_on_failure: boolean;
          batch_delay_sec: number;
        }>("get_settings");
        if (cancelled) return;
        batch.setOptions({
          stopOnFailure: s.batch_stop_on_failure,
          delaySec: s.batch_delay_sec,
        });
        if (s.batch_folder_path) {
          const entries = await scanFolder(s.batch_folder_path).catch(
            () => [] as BatchScriptEntry[],
          );
          if (cancelled) return;
          batch.applyFolder(s.batch_folder_path, entries);
        }
      } catch {
        // get_settings failed — run with defaults, no persistence.
      }
    })();
    return () => {
      cancelled = true;
    };
    // Intentionally empty dep list — restore is once per mount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const persistBatchConfig = useCallback(
    (folderPath: string | null, options: BatchOptions) => {
      invoke("update_batch_config", {
        folderPath,
        stopOnFailure: options.stopOnFailure,
        delaySec: options.delaySec,
      }).catch(() => {
        // Non-fatal; user's in-memory state still reflects the change.
      });
    },
    [],
  );

  const handleBatchFolderChange = useCallback(
    (path: string | null, entries: BatchScriptEntry[]) => {
      batch.applyFolder(path, entries);
      persistBatchConfig(path, batch.options);
    },
    [batch, persistBatchConfig],
  );

  const handleBatchOptionsChange = useCallback(
    (options: BatchOptions) => {
      batch.setOptions(options);
      persistBatchConfig(batch.folderPath, options);
    },
    [batch, persistBatchConfig],
  );

  const logRef = useRef<HTMLDivElement | null>(null);
  const runIdRef = useRef<string | null>(null);
  runIdRef.current = runId;
  const applyProgressRef = useRef(batch.applyProgress);
  applyProgressRef.current = batch.applyProgress;

  useEffect(() => {
    const unlistenLog = listen<ScriptLogPayload>("script-log", (event) => {
      const p = event.payload;
      if (runIdRef.current && p.runId !== runIdRef.current) return;
      setMessages((prev) => [
        ...prev,
        {
          runId: p.runId,
          level: toLogLevel(p.level),
          text: p.text,
          tsMs: p.tsMs,
        },
      ]);
    });
    const unlistenState = listen<ScriptStatePayload>(
      "script-state",
      (event) => {
        const p = event.payload;
        if (runIdRef.current && p.runId !== runIdRef.current) return;
        const next = toRunState(p.state);
        setRunState(next);
        if (next === "paused") {
          // Manual pause leaves breakpointMessage null so the banner and
          // Continue action can distinguish it from a scripted breakpoint.
          setBreakpointMessage(p.breakpointMessage ?? null);
        } else {
          setBreakpointMessage(null);
        }
        if (next === "finished" || next === "failed" || next === "stopped") {
          setRunId(null);
        }
      },
    );
    const unlistenBatchProgress = listen<BatchProgressPayload>(
      "batch-progress",
      (event) => {
        const p = event.payload;
        if (runIdRef.current && p.runId !== runIdRef.current) return;
        applyProgressRef.current({
          file: p.file,
          status: toBatchStatus(p.status),
          exitCode: p.exitCode,
          durationMs: p.durationMs,
        });
      },
    );
    const unlistenBatchFinished = listen<BatchFinishedPayload>(
      "batch-finished",
      (event) => {
        const p = event.payload;
        if (runIdRef.current && p.runId !== runIdRef.current) return;
        setBatchSummary({
          passed: p.passed,
          failed: p.failed,
          total: p.totalRan,
        });
      },
    );
    return () => {
      unlistenLog.then((f) => f());
      unlistenState.then((f) => f());
      unlistenBatchProgress.then((f) => f());
      unlistenBatchFinished.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!autoScroll) return;
    const el = logRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, autoScroll]);

  useEffect(() => {
    saveLayoutPrefs({ logPosition, logCollapsed, showSidebar });
  }, [logPosition, logCollapsed, showSidebar]);

  const handleOpen = useCallback(async () => {
    setErrorBanner(null);
    try {
      const chosen = await open({
        multiple: false,
        filters: [{ name: "Python scripts", extensions: ["py"] }],
      });
      if (!chosen || typeof chosen !== "string") return;
      const text = await invoke<string>("script_read_file", { path: chosen });
      setScriptPath(chosen);
      setSource(text);
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorOpenFailed", { error: String(e) }));
    }
  }, [t]);

  const handleRun = useCallback(async () => {
    if (!scriptPath) return;
    setErrorBanner(null);
    setMessages([]);
    try {
      const id = await invoke<string>("script_run", { path: scriptPath, sessionId });
      runSession.current = sessionId;
      setRunId(id);
      setRunState("running");
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorRunFailed", { error: String(e) }));
    }
  }, [scriptPath, sessionId, t]);

  const handleStop = useCallback(async () => {
    if (!runId) return;
    try {
      await invoke("script_stop", { runId });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorStopFailed", { error: String(e) }));
    }
  }, [runId, t]);

  const handleContinue = useCallback(async () => {
    try {
      await invoke("script_continue", { sessionId: runSession.current });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorContinueFailed", { error: String(e) }));
    }
  }, [t]);

  const handlePause = useCallback(async () => {
    try {
      await invoke("script_pause", { sessionId: runSession.current });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorPauseFailed", { error: String(e) }));
    }
  }, [t]);

  const handleResume = useCallback(async () => {
    try {
      await invoke("script_resume", { sessionId: runSession.current });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorResumeFailed", { error: String(e) }));
    }
  }, [t]);

  const handleStep = useCallback(async () => {
    try {
      await invoke("script_step", { sessionId: runSession.current });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorStepFailed", { error: String(e) }));
    }
  }, [t]);

  const handleRunBatch = useCallback(
    async (selected: BatchScriptEntry[], options: BatchOptions) => {
      if (selected.length === 0) return;
      setErrorBanner(null);
      setMessages([]);
      setBatchSummary(null);
      batch.resetStatuses();
      try {
        const id = await invoke<string>("script_batch_run", {
          files: selected.map((s) => s.absolutePath),
          stopOnFailure: options.stopOnFailure,
          delaySec: options.delaySec,
          sessionId,
        });
        runSession.current = sessionId;
        setRunId(id);
        setRunState("running");
      } catch (e) {
        setErrorBanner(t("scriptPanel.errorBatchRunFailed", { error: String(e) }));
      }
    },
    [batch, sessionId, t],
  );

  const openEntryInEditor = useCallback(
    async (entry: BatchScriptEntry) => {
      setErrorBanner(null);
      try {
        const text = await invoke<string>("script_read_file", {
          path: entry.absolutePath,
        });
        setScriptPath(entry.absolutePath);
        setSource(text);
      } catch (e) {
        setErrorBanner(t("scriptPanel.errorOpenFailed", { error: String(e) }));
      }
    },
    [t],
  );

  const handleClear = useCallback(() => setMessages([]), []);

  const handleCopy = useCallback(() => {
    const text = messages.map((m) => `[${m.level}] ${m.text}`).join("\n");
    void navigator.clipboard?.writeText(text);
  }, [messages]);

  const handleSave = useCallback(async () => {
    setErrorBanner(null);
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const chosen = await save({
        defaultPath: "script-log.txt",
        filters: [{ name: "Log", extensions: ["txt"] }],
      });
      if (!chosen || typeof chosen !== "string") return;
      await invoke("script_save_log", {
        path: chosen,
        messages: messages.map((m) => ({
          level: m.level,
          text: m.text,
          tsMs: m.tsMs,
        })),
        includeHtml: true,
      });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorSaveFailed", { error: String(e) }));
    }
  }, [messages, t]);

  const handleSaveBatchReport = useCallback(async () => {
    if (!batchSummary) return;
    setErrorBanner(null);
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const chosen = await save({
        defaultPath: "batch-report.txt",
        filters: [{ name: "Report", extensions: ["txt"] }],
      });
      if (!chosen || typeof chosen !== "string") return;
      const totalDurationMs = batch.scripts.reduce(
        (acc, s) => acc + (s.durationMs ?? 0),
        0,
      );
      await invoke("save_batch_report", {
        path: chosen,
        summary: {
          passed: batchSummary.passed,
          failed: batchSummary.failed,
          totalRan: batchSummary.total,
          durationMs: totalDurationMs > 0 ? totalDurationMs : null,
          finishedAt: new Date().toISOString(),
          folderPath: batch.folderPath,
        },
        rows: batch.scripts.map((s) => ({
          file: s.relativePath,
          status: s.status,
          exitCode: s.exitCode ?? null,
          durationMs: s.durationMs ?? null,
        })),
        messages: messages.map((m) => ({
          level: m.level,
          text: m.text,
          tsMs: m.tsMs,
        })),
        includeHtml: true,
      });
    } catch (e) {
      setErrorBanner(t("scriptPanel.errorSaveBatchReportFailed", { error: String(e) }));
    }
  }, [batchSummary, batch.scripts, batch.folderPath, messages, t]);

  const running = runState === "running";
  const paused = runState === "paused";
  const active = running || paused;
  const canRun = !!scriptPath && !active;
  const canStop = active && !!runId;

  // Keyboard shortcuts — only fire when the panel is the topmost context.
  // ⌘O open, ⌘R run, ⌘. stop, ⌘S save log, ⌘L clear log.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!(e.metaKey || e.ctrlKey)) return;
      // Don't hijack browser reload unless we're visibly the focused panel:
      // if the event target is inside an editable input other than ours,
      // let it through.
      const target = e.target as HTMLElement | null;
      const inEditableElsewhere =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable) &&
        !target.closest('[data-testid="script-panel"]');
      if (inEditableElsewhere) return;
      const key = e.key.toLowerCase();
      if (key === "o") {
        e.preventDefault();
        void handleOpen();
      } else if (key === "r" && canRun) {
        e.preventDefault();
        void handleRun();
      } else if (key === "." && canStop) {
        e.preventDefault();
        void handleStop();
      } else if (key === "s" && messages.length > 0) {
        e.preventDefault();
        void handleSave();
      } else if (key === "l") {
        e.preventDefault();
        handleClear();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    canRun,
    canStop,
    messages.length,
    handleOpen,
    handleRun,
    handleStop,
    handleSave,
    handleClear,
  ]);

  return (
    <div className="script-panel" data-testid="script-panel">
      <div
        className="script-panel-toolbar"
        data-testid="script-toolbar"
      >
        <div className="script-panel-toolbar-left">
          <button
            className={`toolbar-btn ${showSidebar ? "active" : ""}`}
            onClick={() => setShowSidebar((v) => !v)}
            title={t("scriptPanel.toggleSidebar")}
            aria-label={t("scriptPanel.toggleSidebar")}
            data-testid="script-sidebar-toggle"
          >
            <ListBullets size={14} />
          </button>
          <FileCode size={14} className="script-panel-icon" />
          <span className="script-panel-title">{t("scriptPanel.title")}</span>
          <span
            className={`script-state-indicator state-${runState}`}
            data-testid="script-state-indicator"
            data-state={runState}
            title={t("scriptPanel.stateTitle", { state: runState })}
          />
          {scriptPath && (
            <span className="script-panel-filename" title={scriptPath}>
              {basename(scriptPath)}
            </span>
          )}
        </div>
        {/* Same three tiers as the serial toolbar (gh #239). The header carried
            eleven icon-only buttons, several of which read as duplicates of the
            batch list's — an unlabelled folder icon in both toolbars means two
            different things and looks like one. Running the script is a labelled
            action here; the log's own housekeeping is a menu. */}
        <div className="script-panel-toolbar-right">
          <div className="toolbar-group">
            <button
              className="toolbar-btn"
              onClick={handleOpen}
              title={t("scriptPanel.openScript")}
              data-testid="script-open-btn"
            >
              <FolderOpen size={14} />
              <span>{t("scriptPanel.open")}</span>
            </button>
            <button
              className="toolbar-btn"
              onClick={handleRun}
              disabled={!canRun}
              title={t("scriptPanel.runScript")}
              data-testid="script-run-btn"
            >
              <Play size={14} />
              <span>{t("scriptPanel.run")}</span>
            </button>
            <button
              className="toolbar-btn"
              onClick={paused ? handleResume : handlePause}
              disabled={!active}
              title={paused ? t("scriptPanel.resumeScript") : t("scriptPanel.pauseScript")}
              aria-label={paused ? t("scriptPanel.resumeScript") : t("scriptPanel.pauseScript")}
              data-testid={paused ? "script-resume-btn" : "script-pause-btn"}
            >
              {paused ? <Play size={14} /> : <Pause size={14} />}
            </button>
            <button
              className="toolbar-btn"
              onClick={handleStep}
              disabled={!paused}
              title={t("scriptPanel.stepScript")}
              aria-label={t("scriptPanel.stepScript")}
              data-testid="script-step-btn"
            >
              <SkipForward size={14} />
            </button>
            <button
              className="toolbar-btn"
              onClick={handleStop}
              disabled={!canStop}
              title={t("scriptPanel.stopScript")}
              aria-label={t("scriptPanel.stopScript")}
              data-testid="script-stop-btn"
            >
              <Stop size={14} />
            </button>
          </div>

          <ToolbarOverflow
            label={t("scriptPanel.logOptions")}
            data-testid="script-overflow"
          >
            <button
              className="toolbar-btn"
              onClick={handleSave}
              disabled={messages.length === 0}
              title={t("scriptPanel.saveLog")}
              data-testid="script-save-log-btn"
            >
              <FloppyDisk size={14} />
              <span>{t("scriptPanel.saveLog")}</span>
            </button>
            <button
              className="toolbar-btn"
              onClick={handleCopy}
              disabled={messages.length === 0}
              title={t("scriptPanel.copyLog")}
              data-testid="script-copy-log-btn"
            >
              <Copy size={14} />
              <span>{t("scriptPanel.copyLog")}</span>
            </button>
            <button
              className="toolbar-btn"
              onClick={handleClear}
              disabled={messages.length === 0}
              title={t("scriptPanel.clearLog")}
              data-testid="script-clear-log-btn"
            >
              <Trash size={14} />
              <span>{t("scriptPanel.clearLog")}</span>
            </button>
            <button
              className="toolbar-btn"
              onClick={() =>
                setLogPosition((p) => (p === "bottom" ? "right" : "bottom"))
              }
              disabled={logCollapsed}
              title={
                logPosition === "bottom"
                  ? t("scriptPanel.logAtBottom")
                  : t("scriptPanel.logOnRight")
              }
              data-testid="script-layout-toggle"
              data-layout={logPosition}
            >
              {logPosition === "bottom" ? (
                <Rows size={14} />
              ) : (
                <Columns size={14} />
              )}
              <span>
                {logPosition === "bottom"
                  ? t("scriptPanel.logAtBottom")
                  : t("scriptPanel.logOnRight")}
              </span>
            </button>
            <button
              className="toolbar-toggle"
              aria-pressed={!logCollapsed}
              onClick={() => setLogCollapsed((v) => !v)}
              title={logCollapsed ? t("scriptPanel.showLog") : t("scriptPanel.hideLog")}
              data-testid="script-log-toggle"
              data-collapsed={logCollapsed ? "true" : "false"}
            >
              {logCollapsed ? <EyeSlash size={14} /> : <Eye size={14} />}
              <span>{logCollapsed ? t("scriptPanel.showLog") : t("scriptPanel.hideLog")}</span>
            </button>
            <ToolbarOverflowRow
              label={t("scriptPanel.autoScrollLabel")}
              htmlFor="script-autoscroll"
            >
              <input
                id="script-autoscroll"
                type="checkbox"
                checked={autoScroll}
                onChange={(e) => setAutoScroll(e.target.checked)}
                title={t("scriptPanel.autoScroll")}
                data-testid="script-autoscroll-toggle"
              />
            </ToolbarOverflowRow>
          </ToolbarOverflow>
        </div>
      </div>

      {errorBanner && (
        <div
          className="script-panel-error"
          data-testid="script-panel-error"
        >
          {errorBanner}
        </div>
      )}

      {paused && (
        <div className="script-breakpoint-banner" data-testid="script-breakpoint-banner">
          <div className="script-breakpoint-banner-text">
            {breakpointMessage ? (
              <>
                <strong>{t("scriptPanel.pausedAtBreakpoint")}</strong> {breakpointMessage}
              </>
            ) : (
              <strong>{t("scriptPanel.paused")}</strong>
            )}
          </div>
          <div className="script-breakpoint-banner-actions">
            <button
              className="btn btn-connect"
              onClick={breakpointMessage ? handleContinue : handleResume}
              data-testid="script-continue-btn"
            >
              {t("scriptPanel.continue")}
            </button>
            <button
              className="btn"
              onClick={handleStep}
              disabled={!paused}
              data-testid="script-banner-step-btn"
            >
              {t("scriptPanel.step")}
            </button>
            <button
              className="btn"
              onClick={handleStop}
              data-testid="script-abort-btn"
            >
              {t("scriptPanel.abort")}
            </button>
          </div>
        </div>
      )}

      <div className="script-panel-body">
        {showSidebar ? (
          <ResizableSplitter
            direction="horizontal"
            minFirstPane={160}
            minSecondPane={200}
            defaultFirstPaneSize={220}
            label={t("app.scriptListSplitter")}
          >
            <BatchScriptList
              folderPath={batch.folderPath}
              scripts={batch.scripts}
              options={batch.options}
              isBatchRunning={running}
              onFolderChange={handleBatchFolderChange}
              onScriptsChange={batch.setScripts}
              onOptionsChange={handleBatchOptionsChange}
              onRunBatch={handleRunBatch}
              onScriptDoubleClick={openEntryInEditor}
            />
            <EditorAndLog
              scriptPath={scriptPath}
              source={source}
              messages={messages}
              logRef={logRef}
              logPosition={logPosition}
              logCollapsed={logCollapsed}
              onOpen={handleOpen}
            />
          </ResizableSplitter>
        ) : (
          <EditorAndLog
            scriptPath={scriptPath}
            source={source}
            messages={messages}
            logRef={logRef}
            logPosition={logPosition}
            logCollapsed={logCollapsed}
            onOpen={handleOpen}
          />
        )}
      </div>

      {(running && batch.scripts.length > 0) || batchSummary ? (
        <div className="batch-progress-row">
          <BatchProgressBar
            scripts={batch.scripts}
            summary={batchSummary}
            running={running}
          />
          {batchSummary && (
            <button
              className="btn"
              onClick={handleSaveBatchReport}
              title={t("scriptPanel.saveBatchReportTitle")}
              data-testid="batch-save-report-btn"
            >
              <FloppyDisk size={14} /> {t("scriptPanel.saveReport")}
            </button>
          )}
        </div>
      ) : null}
    </div>
  );
}

interface EditorAndLogProps {
  scriptPath: string | null;
  source: string;
  messages: LogMessage[];
  logRef: React.RefObject<HTMLDivElement | null>;
  logPosition: LogPosition;
  logCollapsed: boolean;
  onOpen: () => void | Promise<void>;
}

function EditorAndLog({
  scriptPath,
  source,
  messages,
  logRef,
  logPosition,
  logCollapsed,
  onOpen,
}: EditorAndLogProps) {
  const { t } = useTranslation();
  if (!scriptPath) {
    return (
      <div className="script-panel-main">
        <div className="script-panel-content">
          <div className="script-panel-placeholder">
            <FileCode size={48} className="script-panel-placeholder-icon" />
            <p className="script-panel-placeholder-text">
              {t("scriptPanel.openToEdit")}
            </p>
            <button
              className="btn btn-connect script-panel-open-btn"
              onClick={onOpen}
              data-testid="script-open-placeholder-btn"
            >
              {t("scriptPanel.openButton")}
            </button>
          </div>
        </div>
      </div>
    );
  }

  const editor = <PythonSourceView source={source} />;
  const log = (
    <div
      className="script-panel-log"
      data-testid="script-log"
      ref={logRef}
    >
      {messages.length === 0 ? (
        <div className="script-panel-log-empty">{t("scriptPanel.noOutput")}</div>
      ) : (
        messages.map((m, idx) => (
          <div
            key={idx}
            className={`script-log-line level-${m.level}`}
            data-testid={`script-log-line-${idx}`}
          >
            <span className="script-log-level">[{m.level}]</span>{" "}
            <span className="script-log-text">{m.text}</span>
          </div>
        ))
      )}
    </div>
  );

  if (logCollapsed) {
    return (
      <div
        className="script-panel-main"
        data-testid="script-main"
        data-log-position={logPosition}
        data-log-collapsed="true"
      >
        {editor}
      </div>
    );
  }

  return (
    <div
      className="script-panel-main"
      data-testid="script-main"
      data-log-position={logPosition}
      data-log-collapsed="false"
    >
      <ResizableSplitter
        direction={logPosition === "right" ? "horizontal" : "vertical"}
        minFirstPane={120}
        minSecondPane={80}
        label={t("app.scriptEditorLogSplitter")}
      >
        {editor}
        {log}
      </ResizableSplitter>
    </div>
  );
}

function BatchProgressBar({
  scripts,
  summary,
  running,
}: {
  scripts: BatchScriptEntry[];
  summary: { passed: number; failed: number; total: number } | null;
  running: boolean;
}) {
  const { t } = useTranslation();
  const total = scripts.length;
  const passed = scripts.filter((s) => s.status === "passed").length;
  const failed = scripts.filter((s) => s.status === "failed").length;
  const done = passed + failed + scripts.filter((s) => s.status === "skipped").length;
  const currentIdx = scripts.findIndex((s) => s.status === "running");
  const currentFile =
    currentIdx >= 0 ? scripts[currentIdx].relativePath : null;
  const percent = total === 0 ? 0 : Math.round((done / total) * 100);

  const label = summary
    ? t("scriptPanel.batchFinished", { passed: summary.passed, failed: summary.failed })
    : running
      ? currentFile
        ? t("scriptPanel.batchRunning", { index: currentIdx + 1, total, file: currentFile })
        : t("scriptPanel.batchStarting")
      : t("scriptPanel.batchDone", { done, total });

  return (
    <div
      className="batch-progress-bar"
      data-testid="batch-progress"
    >
      <div className="batch-progress-track">
        <div
          className="batch-progress-fill"
          style={{ width: `${percent}%` }}
        />
      </div>
      <div
        className="batch-progress-summary"
        data-testid="batch-progress-summary"
      >
        {label}{" "}
        {!summary && total > 0 && (
          <span className="batch-progress-tally">
            (<span className="tally-pass">{passed}✓</span>{" "}
            <span className="tally-fail">{failed}✗</span>)
          </span>
        )}
      </div>
    </div>
  );
}
