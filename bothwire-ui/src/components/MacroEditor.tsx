import { useState, useEffect, useId } from "react";
import useModalDialog from "../hooks/useModalDialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  Plus,
  Trash,
  ArrowUp,
  ArrowDown,
  FloppyDisk,
  X,
  Pencil,
} from "@phosphor-icons/react";

export interface MacroAction {
  action_type: string;
  text: string | null;
  delay_ms: number | null;
}

export interface Macro {
  id: string;
  name: string;
  actions: MacroAction[];
  shortcut_number: number | null;
}

interface MacroEditorProps {
  open: boolean;
  onClose: () => void;
  onMacrosChanged: () => void;
}

function newAction(): MacroAction {
  return { action_type: "send", text: "", delay_ms: null };
}

function generateId(): string {
  return crypto.randomUUID();
}

export default function MacroEditor({
  open,
  onClose,
  onMacrosChanged,
}: MacroEditorProps) {
  const { t } = useTranslation();
  const dialog = useModalDialog(open, onClose);
  const titleId = useId();
  const nameId = useId();
  const shortcutId = useId();
  const [macros, setMacros] = useState<Macro[]>([]);
  const [editingMacro, setEditingMacro] = useState<Macro | null>(null);
  const [, setIsNew] = useState(false);

  useEffect(() => {
    if (open) {
      loadMacros();
    }
  }, [open]);

  const loadMacros = async () => {
    try {
      const list = await invoke<Macro[]>("macro_list");
      setMacros(list);
    } catch (e) {
      console.error("Failed to load macros:", e);
    }
  };

  const handleNew = () => {
    setEditingMacro({
      id: generateId(),
      name: "",
      actions: [newAction()],
      shortcut_number: null,
    });
    setIsNew(true);
  };

  const handleEdit = (macro: Macro) => {
    setEditingMacro({ ...macro, actions: macro.actions.map((a) => ({ ...a })) });
    setIsNew(false);
  };

  const handleDelete = async (id: string) => {
    try {
      await invoke("macro_delete", { id });
      await loadMacros();
      onMacrosChanged();
      if (editingMacro?.id === id) {
        setEditingMacro(null);
      }
    } catch (e) {
      console.error("Failed to delete macro:", e);
    }
  };

  const handleSave = async () => {
    if (!editingMacro) return;
    try {
      await invoke("macro_save", { macroData: editingMacro });
      await loadMacros();
      onMacrosChanged();
      setEditingMacro(null);
    } catch (e) {
      console.error("Failed to save macro:", e);
    }
  };

  const handleCancel = () => {
    setEditingMacro(null);
  };

  const updateAction = (index: number, updates: Partial<MacroAction>) => {
    if (!editingMacro) return;
    const actions = [...editingMacro.actions];
    actions[index] = { ...actions[index], ...updates };
    // When switching type, reset fields
    if (updates.action_type) {
      if (updates.action_type === "delay") {
        actions[index].text = null;
        actions[index].delay_ms = actions[index].delay_ms ?? 100;
      } else {
        actions[index].text = actions[index].text ?? "";
        actions[index].delay_ms = null;
      }
    }
    setEditingMacro({ ...editingMacro, actions });
  };

  const addAction = () => {
    if (!editingMacro) return;
    setEditingMacro({
      ...editingMacro,
      actions: [...editingMacro.actions, newAction()],
    });
  };

  const removeAction = (index: number) => {
    if (!editingMacro) return;
    const actions = editingMacro.actions.filter((_, i) => i !== index);
    setEditingMacro({ ...editingMacro, actions });
  };

  const moveAction = (index: number, direction: -1 | 1) => {
    if (!editingMacro) return;
    const newIndex = index + direction;
    if (newIndex < 0 || newIndex >= editingMacro.actions.length) return;
    const actions = [...editingMacro.actions];
    [actions[index], actions[newIndex]] = [actions[newIndex], actions[index]];
    setEditingMacro({ ...editingMacro, actions });
  };

  if (!open) return null;

  return (
    <div className="dialog-overlay" onClick={onClose}>
      <div
        className="macro-editor-dialog"
        onClick={(e) => e.stopPropagation()}
        data-testid="macro-editor"
        {...dialog}
        aria-labelledby={titleId}
      >
        <div className="macro-editor-header">
          <h2 className="dialog-title" id={titleId}>{t("macroEditor.title")}</h2>
          <button
            className="icon-button"
            onClick={onClose}
            title={t("common.close")}
            aria-label={t("common.close")}
            data-testid="macro-editor-close"
          >
            <X size={16} />
          </button>
        </div>

        <div className="macro-editor-body">
          {/* Left: macro list */}
          <div className="macro-editor-list">
            <div className="macro-editor-list-header">
              <span className="macro-editor-list-title">{t("macroEditor.savedMacros")}</span>
              <button
                className="toolbar-btn"
                onClick={handleNew}
                title={t("macroEditor.newMacroTitle")}
                data-testid="new-macro-btn"
              >
                <Plus size={12} />
                <span>{t("macroEditor.new")}</span>
              </button>
            </div>
            <div className="macro-editor-list-items">
              {macros.length === 0 && (
                <div className="macro-editor-empty">{t("macroEditor.noMacrosDefined")}</div>
              )}
              {macros.map((m) => (
                <div
                  key={m.id}
                  className={`macro-editor-item ${editingMacro?.id === m.id ? "selected" : ""}`}
                  data-testid="macro-item"
                >
                  <div
                    className="macro-editor-item-info"
                    onClick={() => handleEdit(m)}
                  >
                    <span className="macro-editor-item-name">{m.name || t("macroEditor.unnamed")}</span>
                    <span className="macro-editor-item-meta">
                      {t("macroEditor.actionsCount", { count: m.actions.length })}
                      {m.shortcut_number ? t("macroEditor.shortcutLabel", { number: m.shortcut_number }) : ""}
                    </span>
                  </div>
                  <div className="macro-editor-item-actions">
                    <button
                      className="icon-button"
                      onClick={() => handleEdit(m)}
                      title={t("macroEditor.edit")}
                      aria-label={t("macroEditor.edit")}
                    >
                      <Pencil size={12} />
                    </button>
                    <button
                      className="icon-button"
                      onClick={() => handleDelete(m.id)}
                      title={t("macroEditor.delete")}
                      aria-label={t("macroEditor.delete")}
                      data-testid="delete-macro-btn"
                    >
                      <Trash size={12} />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </div>

          {/* Right: edit form */}
          <div className="macro-editor-form">
            {editingMacro ? (
              <>
                <div className="form-row">
                  <label htmlFor={nameId}>{t("macroEditor.nameLabel")}</label>
                  <input
                    id={nameId}
                    className="form-input"
                    value={editingMacro.name}
                    onChange={(e) =>
                      setEditingMacro({ ...editingMacro, name: e.target.value })
                    }
                    placeholder={t("macroEditor.namePlaceholder")}
                    data-testid="macro-name-input"
                  />
                </div>

                <div className="form-row">
                  <label htmlFor={shortcutId}>{t("macroEditor.shortcut")}</label>
                  <select
                    id={shortcutId}
                    className="form-select"
                    value={editingMacro.shortcut_number ?? ""}
                    onChange={(e) =>
                      setEditingMacro({
                        ...editingMacro,
                        shortcut_number: e.target.value
                          ? parseInt(e.target.value)
                          : null,
                      })
                    }
                    data-testid="macro-shortcut-select"
                  >
                    <option value="">{t("macroEditor.none")}</option>
                    {[1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => (
                      <option key={n} value={n}>
                        Ctrl+{n}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="macro-actions-header">
                  <label>{t("macroEditor.actions")}</label>
                  <button
                    className="toolbar-btn"
                    onClick={addAction}
                    title={t("macroEditor.addAction")}
                    data-testid="add-action-btn"
                  >
                    <Plus size={12} />
                    <span>{t("macroEditor.add")}</span>
                  </button>
                </div>

                <div className="macro-actions-list">
                  {editingMacro.actions.map((action, i) => (
                    <div key={i} className="macro-action-row" data-testid="macro-action">
                      <select
                        className="form-select macro-action-type"
                        aria-label={t("macroEditor.actionType")}
                        value={action.action_type}
                        onChange={(e) =>
                          updateAction(i, { action_type: e.target.value })
                        }
                      >
                        <option value="send">{t("macroEditor.actionTypeSend")}</option>
                        <option value="send_hex">{t("macroEditor.actionTypeSendHex")}</option>
                        <option value="delay">{t("macroEditor.actionTypeDelay")}</option>
                      </select>

                      {action.action_type === "delay" ? (
                        <input
                          className="form-input macro-action-input"
                          type="number"
                          min={0}
                          value={action.delay_ms ?? 100}
                          onChange={(e) =>
                            updateAction(i, {
                              delay_ms: parseInt(e.target.value) || 0,
                            })
                          }
                          placeholder="ms"
                        />
                      ) : (
                        <input
                          className="form-input macro-action-input"
                          value={action.text ?? ""}
                          onChange={(e) =>
                            updateAction(i, { text: e.target.value })
                          }
                          placeholder={
                            action.action_type === "send_hex"
                              ? "41 42 43"
                              : "text\\r\\n"
                          }
                        />
                      )}

                      <button
                        className="icon-button"
                        onClick={() => moveAction(i, -1)}
                        disabled={i === 0}
                        title={t("macroEditor.moveUp")}
                        aria-label={t("macroEditor.moveUp")}
                      >
                        <ArrowUp size={12} />
                      </button>
                      <button
                        className="icon-button"
                        onClick={() => moveAction(i, 1)}
                        disabled={i === editingMacro.actions.length - 1}
                        title={t("macroEditor.moveDown")}
                        aria-label={t("macroEditor.moveDown")}
                      >
                        <ArrowDown size={12} />
                      </button>
                      <button
                        className="icon-button"
                        onClick={() => removeAction(i)}
                        title={t("macroEditor.removeAction")}
                        aria-label={t("macroEditor.removeAction")}
                      >
                        <Trash size={12} />
                      </button>
                    </div>
                  ))}
                </div>

                <div className="macro-editor-buttons">
                  <button className="btn btn-cancel" onClick={handleCancel}>
                    {t("common.cancel")}
                  </button>
                  <button
                    className="btn btn-connect"
                    onClick={handleSave}
                    disabled={!editingMacro.name.trim()}
                    data-testid="save-macro-btn"
                  >
                    <FloppyDisk size={14} />
                    <span>{t("macroEditor.save")}</span>
                  </button>
                </div>
              </>
            ) : (
              <div className="macro-editor-placeholder">
                {t("macroEditor.selectPrompt")}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
