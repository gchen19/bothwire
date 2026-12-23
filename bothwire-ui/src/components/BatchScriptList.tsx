// Batch script sidebar — port of legacy/swift/Binate/Views/BatchScriptListView.swift.
// Drag-reorderable list of .py files in a chosen folder, per-row select
// checkbox, per-row run status, plus a toolbar (folder / run-selected /
// options / rescan) and a Select-All bar.

import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  FolderOpen,
  Play,
  Gear,
  ArrowsClockwise,
  FileText,
  X,
} from "@phosphor-icons/react";
import useAnchoredPopover from "../hooks/useAnchoredPopover";

export type BatchRowStatus =
  | "pending"
  | "running"
  | "passed"
  | "failed"
  | "skipped";

export interface BatchScriptEntry {
  relativePath: string;
  absolutePath: string;
  isSelected: boolean;
  status: BatchRowStatus;
  exitCode?: number;
  durationMs?: number;
}

export interface BatchOptions {
  stopOnFailure: boolean;
  delaySec: number;
}

interface BatchScriptListProps {
  folderPath: string | null;
  scripts: BatchScriptEntry[];
  options: BatchOptions;
  isBatchRunning: boolean;
  onFolderChange: (path: string | null, scripts: BatchScriptEntry[]) => void;
  onScriptsChange: (scripts: BatchScriptEntry[]) => void;
  onOptionsChange: (options: BatchOptions) => void;
  onRunBatch: (selected: BatchScriptEntry[], options: BatchOptions) => void;
  onScriptDoubleClick: (entry: BatchScriptEntry) => void;
}

interface ScriptFileInfo {
  relativePath: string;
  absolutePath: string;
  sizeBytes: number;
  modifiedMs: number;
}

function abbreviate(path: string): string {
  // Keep the last 2 segments so long paths don't wrap the sidebar.
  const parts = path.split(/[/\\]/).filter(Boolean);
  if (parts.length <= 2) return path;
  return "…/" + parts.slice(-2).join("/");
}

export async function scanFolder(path: string): Promise<BatchScriptEntry[]> {
  const files = await invoke<ScriptFileInfo[]>("script_list_folder", { path });
  return files.map((f) => ({
    relativePath: f.relativePath,
    absolutePath: f.absolutePath,
    isSelected: true,
    status: "pending" as const,
  }));
}

export default function BatchScriptList({
  folderPath,
  scripts,
  options,
  isBatchRunning,
  onFolderChange,
  onScriptsChange,
  onOptionsChange,
  onRunBatch,
  onScriptDoubleClick,
}: BatchScriptListProps) {
  const [showOptions, setShowOptions] = useState(false);
  const optionsButtonRef = useRef<HTMLButtonElement>(null);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { t } = useTranslation();

  const selectedCount = scripts.filter((s) => s.isSelected).length;

  const pickFolder = useCallback(async () => {
    setError(null);
    try {
      const chosen = await openDialog({
        directory: true,
        multiple: false,
      });
      if (!chosen || typeof chosen !== "string") return;
      const entries = await scanFolder(chosen);
      onFolderChange(chosen, entries);
    } catch (e) {
      setError(t("batchScriptList.folderScanFailed", { error: String(e) }));
    }
  }, [onFolderChange]);

  const rescan = useCallback(async () => {
    if (!folderPath) return;
    setError(null);
    try {
      const fresh = await scanFolder(folderPath);
      // Preserve selection state for paths that still exist.
      const prevByPath = new Map(scripts.map((s) => [s.relativePath, s]));
      const merged = fresh.map((f) => {
        const prev = prevByPath.get(f.relativePath);
        return prev ? { ...f, isSelected: prev.isSelected } : f;
      });
      onScriptsChange(merged);
    } catch (e) {
      setError(t("batchScriptList.rescanFailed", { error: String(e) }));
    }
  }, [folderPath, scripts, onScriptsChange]);

  const toggleRow = useCallback(
    (idx: number) => {
      onScriptsChange(
        scripts.map((s, i) =>
          i === idx ? { ...s, isSelected: !s.isSelected } : s,
        ),
      );
    },
    [scripts, onScriptsChange],
  );

  const removeRow = useCallback(
    (idx: number) => {
      onScriptsChange(scripts.filter((_, i) => i !== idx));
    },
    [scripts, onScriptsChange],
  );

  const selectAll = useCallback(() => {
    onScriptsChange(scripts.map((s) => ({ ...s, isSelected: true })));
  }, [scripts, onScriptsChange]);

  const selectNone = useCallback(() => {
    onScriptsChange(scripts.map((s) => ({ ...s, isSelected: false })));
  }, [scripts, onScriptsChange]);

  const handleRun = useCallback(() => {
    const selected = scripts.filter((s) => s.isSelected);
    if (selected.length === 0) return;
    onRunBatch(selected, options);
  }, [scripts, options, onRunBatch]);

  const handleDragStart = (idx: number) => (e: React.DragEvent) => {
    setDragIndex(idx);
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", String(idx));
  };
  const handleDragOver = (idx: number) => (e: React.DragEvent) => {
    if (dragIndex === null) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (dragIndex === idx) return;
  };
  const handleDrop = (idx: number) => (e: React.DragEvent) => {
    e.preventDefault();
    if (dragIndex === null || dragIndex === idx) {
      setDragIndex(null);
      return;
    }
    const next = scripts.slice();
    const [moved] = next.splice(dragIndex, 1);
    next.splice(idx, 0, moved);
    onScriptsChange(next);
    setDragIndex(null);
  };
  const handleDragEnd = () => setDragIndex(null);

  return (
    <div className="batch-script-list" data-testid="batch-list">
      {/* One folder control, not two (gh #239). This toolbar's unlabelled folder
          icon meant "pick a folder of scripts" while the script header's meant
          "open one .py file" — different actions, identical icon, neither
          labelled, so they read as the same button duplicated. Choosing the
          folder now happens where the folder is: the empty state below asks for
          one, and the folder line itself changes it. */}
      <div className="batch-toolbar" data-testid="batch-toolbar">
        <button
          className="toolbar-btn"
          onClick={handleRun}
          disabled={selectedCount === 0 || isBatchRunning}
          title={t("batchScriptList.runSelected")}
          data-testid="batch-run-btn"
        >
          <Play size={14} />
          <span>{t("batchScriptList.run")}</span>
        </button>
        <div className="batch-options-wrapper">
          <button
            ref={optionsButtonRef}
            className="toolbar-btn"
            onClick={() => setShowOptions((v) => !v)}
            title={t("batchScriptList.batchOptions")}
            aria-label={t("batchScriptList.batchOptions")}
            data-testid="batch-options-btn"
          >
            <Gear size={14} />
          </button>
          {showOptions && (
            <BatchOptionsPopover
              anchorRef={optionsButtonRef}
              options={options}
              onChange={onOptionsChange}
              onClose={() => setShowOptions(false)}
            />
          )}
        </div>
        <button
          className="toolbar-btn"
          onClick={rescan}
          disabled={!folderPath}
          title={t("batchScriptList.rescanFolder")}
          aria-label={t("batchScriptList.rescanFolder")}
          data-testid="batch-rescan-btn"
        >
          <ArrowsClockwise size={14} />
        </button>
      </div>

      {folderPath && (
        <button
          className="batch-folder-label"
          onClick={pickFolder}
          title={t("batchScriptList.changeFolder", { path: folderPath })}
          data-testid="batch-folder-change"
        >
          <FolderOpen size={11} />
          <span>{abbreviate(folderPath)}</span>
        </button>
      )}

      {error && <div className="batch-error">{error}</div>}

      <div className="batch-list-body">
        {folderPath === null ? (
          <button
            className="batch-placeholder batch-placeholder-btn"
            onClick={pickFolder}
            data-testid="batch-folder-btn"
          >
            <FolderOpen size={16} />
            <span>{t("batchScriptList.openFolderPrompt")}</span>
          </button>
        ) : scripts.length === 0 ? (
          <div className="batch-placeholder">{t("batchScriptList.noPyFilesFound")}</div>
        ) : (
          <ul className="batch-rows" onDragEnd={handleDragEnd}>
            {scripts.map((entry, idx) => (
              <li
                key={entry.absolutePath}
                className={`batch-row status-${entry.status} ${dragIndex === idx ? "dragging" : ""}`}
                draggable
                onDragStart={handleDragStart(idx)}
                onDragOver={handleDragOver(idx)}
                onDrop={handleDrop(idx)}
                onDoubleClick={() => onScriptDoubleClick(entry)}
                data-testid={`batch-row-${idx}`}
              >
                <input
                  type="checkbox"
                  checked={entry.isSelected}
                  onChange={() => toggleRow(idx)}
                  data-testid={`batch-row-checkbox-${idx}`}
                  aria-label={t("batchScriptList.includeScript", { name: entry.relativePath })}
                />
                <StatusDot status={entry.status} />
                <FileText size={12} className="batch-row-icon" />
                <span
                  className="batch-row-name"
                  title={entry.relativePath}
                >
                  {entry.relativePath}
                </span>
                <button
                  className="batch-row-remove"
                  onClick={(e) => {
                    e.stopPropagation();
                    removeRow(idx);
                  }}
                  title={t("batchScriptList.removeFromList")}
                  aria-label={t("common.remove")}
                >
                  <X size={10} />
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>

      {scripts.length > 0 && (
        <div className="batch-select-bar">
          <button onClick={selectAll}>{t("batchScriptList.selectAll")}</button>
          <button onClick={selectNone}>{t("batchScriptList.selectNone")}</button>
          <span className="batch-count">
            {selectedCount} / {scripts.length}
          </span>
        </div>
      )}
    </div>
  );
}

function StatusDot({ status }: { status: BatchRowStatus }) {
  return (
    <span
      className={`batch-status-dot status-${status}`}
      data-testid={`batch-status-${status}`}
      title={status}
    />
  );
}

function BatchOptionsPopover({
  anchorRef,
  options,
  onChange,
  onClose,
}: {
  anchorRef: React.RefObject<HTMLButtonElement | null>;
  options: BatchOptions;
  onChange: (o: BatchOptions) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const popoverRef = useRef<HTMLDivElement>(null);
  useAnchoredPopover(true, anchorRef, popoverRef);
  return (
    <div ref={popoverRef} className="batch-options-popover" data-testid="batch-options-popover">
      <div className="batch-options-header">
        <strong>{t("batchScriptList.batchOptionsHeading")}</strong>
        <button onClick={onClose} title={t("common.close")} aria-label={t("batchScriptList.closeOptions")}>
          <X size={12} />
        </button>
      </div>
      <label className="batch-options-row">
        <input
          type="checkbox"
          checked={options.stopOnFailure}
          onChange={(e) =>
            onChange({ ...options, stopOnFailure: e.target.checked })
          }
          data-testid="batch-option-stop-on-failure"
        />
        <span>{t("batchScriptList.stopOnFirstFailure")}</span>
      </label>
      <label className="batch-options-row">
        <span>{t("batchScriptList.interScriptDelay")}</span>
        <input
          type="number"
          className="form-input"
          min={0}
          step={0.1}
          value={options.delaySec}
          onChange={(e) =>
            onChange({
              ...options,
              delaySec: Math.max(0, Number(e.target.value) || 0),
            })
          }
          data-testid="batch-option-delay"
        />
      </label>
    </div>
  );
}

/**
 * Thin wrapper around batch state so consumers can drive it via a single
 * setter object. Not strictly required — callers can manage the pieces
 * themselves — but mirrors the Swift BatchConfigStore shape.
 */
export function useBatchState(initial?: {
  folderPath?: string | null;
  options?: BatchOptions;
}) {
  const [folderPath, setFolderPath] = useState<string | null>(
    initial?.folderPath ?? null,
  );
  const [scripts, setScripts] = useState<BatchScriptEntry[]>([]);
  const [options, setOptions] = useState<BatchOptions>(
    initial?.options ?? { stopOnFailure: true, delaySec: 0 },
  );

  const applyFolder = useCallback(
    (path: string | null, entries: BatchScriptEntry[]) => {
      setFolderPath(path);
      setScripts(entries);
    },
    [],
  );

  // Reset per-row status (used when starting a new batch).
  const resetStatuses = useCallback(() => {
    setScripts((prev) =>
      prev.map((s) => ({ ...s, status: "pending", exitCode: undefined, durationMs: undefined })),
    );
  }, []);

  // Apply a status update from a batch-progress event.
  const applyProgress = useCallback(
    (update: {
      file: string;
      status: BatchRowStatus;
      exitCode?: number;
      durationMs?: number;
    }) => {
      setScripts((prev) =>
        prev.map((s) =>
          s.absolutePath === update.file || s.relativePath === update.file
            ? {
                ...s,
                status: update.status,
                exitCode: update.exitCode,
                durationMs: update.durationMs,
              }
            : s,
        ),
      );
    },
    [],
  );

  return {
    folderPath,
    scripts,
    options,
    setScripts,
    setOptions,
    applyFolder,
    resetStatuses,
    applyProgress,
  };
}

