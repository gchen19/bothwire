import { useState, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Play, Pencil } from "@phosphor-icons/react";
import useAnchoredPopover from "../hooks/useAnchoredPopover";

interface Macro {
  id: string;
  name: string;
  actions: { action_type: string; text: string | null; delay_ms: number | null }[];
  shortcut_number: number | null;
}

interface MacroListProps {
  open: boolean;
  onClose: () => void;
  onEditMacros: () => void;
  anchorRef: React.RefObject<HTMLButtonElement | null>;
  /** Bumped whenever macros are saved/deleted elsewhere; triggers a re-fetch. */
  refreshSignal?: number;
  /** The session a macro runs on. */
  sessionId?: string | null;
}

export default function MacroList({
  open,
  onClose,
  onEditMacros,
  anchorRef,
  refreshSignal,
  sessionId,
}: MacroListProps) {
  const { t } = useTranslation();
  const [macros, setMacros] = useState<Macro[]>([]);
  const [running, setRunning] = useState<string | null>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  useAnchoredPopover(open, anchorRef, popoverRef);

  useEffect(() => {
    if (open) {
      loadMacros();
    }
  }, [open, refreshSignal]);

  // Close on outside click
  useEffect(() => {
    if (!open) return;
    const handler = (e: MouseEvent) => {
      if (
        popoverRef.current &&
        !popoverRef.current.contains(e.target as Node) &&
        anchorRef.current &&
        !anchorRef.current.contains(e.target as Node)
      ) {
        onClose();
      }
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [open, onClose, anchorRef]);

  // Keyboard: focus moves into the popover on open, and Escape closes it with
  // focus back on the toolbar button that opened it (gh #322). Without this the
  // popover opened "somewhere else" for a keyboard user and could only be
  // dismissed with a pointer.
  useEffect(() => {
    if (!open) return;
    popoverRef.current?.querySelector<HTMLElement>("button:not([disabled])")?.focus();
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      onClose();
      anchorRef.current?.focus();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [open, onClose, anchorRef]);

  const loadMacros = async () => {
    try {
      const list = await invoke<Macro[]>("macro_list");
      setMacros(list);
    } catch (e) {
      console.error("Failed to load macros:", e);
    }
  };

  const handleRun = async (id: string) => {
    setRunning(id);
    try {
      await invoke("macro_run", { id, sessionId });
    } catch (e) {
      console.error("Failed to run macro:", e);
    } finally {
      setRunning(null);
    }
  };

  if (!open) return null;

  return (
    <div
      className="macro-list-popover"
      ref={popoverRef}
      data-testid="macro-list"
      role="dialog"
      aria-label={t("macroList.title")}
    >
      <div className="macro-list-header">
        <span className="macro-list-title">{t("macroList.title")}</span>
        <button
          className="toolbar-btn"
          onClick={() => {
            onClose();
            onEditMacros();
          }}
          title={t("macroList.editMacros")}
          data-testid="edit-macros-btn"
        >
          <Pencil size={12} />
          <span>{t("macroList.edit")}</span>
        </button>
      </div>
      <div className="macro-list-items">
        {macros.length === 0 && (
          <div className="macro-list-empty">
            {t("macroList.noMacros")}
          </div>
        )}
        {macros.map((m) => (
          <div key={m.id} className="macro-list-item" data-testid="macro-list-entry">
            <div className="macro-list-item-info">
              <span className="macro-list-item-name">{m.name}</span>
              {m.shortcut_number && (
                <span className="macro-list-item-shortcut">
                  Ctrl+{m.shortcut_number}
                </span>
              )}
            </div>
            <button
              className="toolbar-btn macro-run-btn"
              onClick={() => handleRun(m.id)}
              disabled={running === m.id}
              title={t("macroList.runMacro")}
              data-testid="run-macro-btn"
            >
              <Play size={12} weight="fill" />
              <span>{running === m.id ? "..." : t("macroList.run")}</span>
            </button>
          </div>
        ))}
      </div>
    </div>
  );
}
