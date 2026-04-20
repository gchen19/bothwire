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
  Stop,
  Trash,
  FloppyDisk,
  Copy,
} from "@phosphor-icons/react";
import { highlightPython, PyToken } from "../utils/pythonHighlight";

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

type RunState = "idle" | "running" | "finished" | "failed" | "stopped";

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

export default function ScriptPanel() {
  const [scriptPath, setScriptPath] = useState<string | null>(null);
  const [source, setSource] = useState<string>("");
  const [messages, setMessages] = useState<LogMessage[]>([]);
  const [runId, setRunId] = useState<string | null>(null);
  const [runState, setRunState] = useState<RunState>("idle");
  const [autoScroll, setAutoScroll] = useState(true);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);

  const logRef = useRef<HTMLDivElement | null>(null);
  const runIdRef = useRef<string | null>(null);
  runIdRef.current = runId;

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
        if (next === "finished" || next === "failed" || next === "stopped") {
          setRunId(null);
        }
      },
    );
    return () => {
      unlistenLog.then((f) => f());
      unlistenState.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!autoScroll) return;
    const el = logRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, autoScroll]);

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
      setErrorBanner(`Open failed: ${String(e)}`);
    }
  }, []);

  const handleRun = useCallback(async () => {
    if (!scriptPath) return;
    setErrorBanner(null);
    setMessages([]);
    try {
      const id = await invoke<string>("script_run", { path: scriptPath });
      setRunId(id);
      setRunState("running");
    } catch (e) {
      setErrorBanner(`Run failed: ${String(e)}`);
    }
  }, [scriptPath]);

  const handleStop = useCallback(async () => {
    if (!runId) return;
    try {
      await invoke("script_stop", { runId });
    } catch (e) {
      setErrorBanner(`Stop failed: ${String(e)}`);
    }
  }, [runId]);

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
      setErrorBanner(`Save failed: ${String(e)}`);
    }
  }, [messages]);

  const running = runState === "running";
  const canRun = !!scriptPath && !running;
  const canStop = running && !!runId;

  return (
    <div className="script-panel" data-testid="script-panel">
      <div
        className="script-panel-toolbar"
        data-testid="script-toolbar"
      >
        <div className="script-panel-toolbar-left">
          <FileCode size={14} className="script-panel-icon" />
          <span className="script-panel-title">Script</span>
          <span
            className={`script-state-indicator state-${runState}`}
            data-testid="script-state-indicator"
            data-state={runState}
            title={`State: ${runState}`}
          />
          {scriptPath && (
            <span className="script-panel-filename" title={scriptPath}>
              {basename(scriptPath)}
            </span>
          )}
        </div>
        <div className="script-panel-toolbar-right">
          <button
            className="toolbar-btn"
            onClick={handleOpen}
            title="Open script..."
            data-testid="script-open-btn"
          >
            <FolderOpen size={14} />
          </button>
          <button
            className="toolbar-btn"
            onClick={handleRun}
            disabled={!canRun}
            title="Run script"
            data-testid="script-run-btn"
          >
            <Play size={14} />
          </button>
          <button
            className="toolbar-btn"
            onClick={handleStop}
            disabled={!canStop}
            title="Stop script"
            data-testid="script-stop-btn"
          >
            <Stop size={14} />
          </button>
          <span className="script-panel-toolbar-sep" />
          <button
            className="toolbar-btn"
            onClick={handleSave}
            disabled={messages.length === 0}
            title="Save log..."
            data-testid="script-save-log-btn"
          >
            <FloppyDisk size={14} />
          </button>
          <button
            className="toolbar-btn"
            onClick={handleCopy}
            disabled={messages.length === 0}
            title="Copy log"
            data-testid="script-copy-log-btn"
          >
            <Copy size={14} />
          </button>
          <button
            className="toolbar-btn"
            onClick={handleClear}
            disabled={messages.length === 0}
            title="Clear log"
            data-testid="script-clear-log-btn"
          >
            <Trash size={14} />
          </button>
          <label
            className="script-panel-autoscroll"
            title="Auto-scroll log to bottom"
          >
            <input
              type="checkbox"
              checked={autoScroll}
              onChange={(e) => setAutoScroll(e.target.checked)}
              data-testid="script-autoscroll-toggle"
            />
            <span>Auto</span>
          </label>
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

      <div className="script-panel-body">
        {!scriptPath ? (
          <div className="script-panel-content">
            <div className="script-panel-placeholder">
              <FileCode size={48} className="script-panel-placeholder-icon" />
              <p className="script-panel-placeholder-text">
                Open a script to edit
              </p>
              <button
                className="btn btn-connect script-panel-open-btn"
                onClick={handleOpen}
                data-testid="script-open-placeholder-btn"
              >
                Open...
              </button>
            </div>
          </div>
        ) : (
          <>
            <PythonSourceView source={source} />

            <div
              className="script-panel-log"
              data-testid="script-log"
              ref={logRef}
            >
              {messages.length === 0 ? (
                <div className="script-panel-log-empty">No output yet.</div>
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
          </>
        )}
      </div>
    </div>
  );
}
