import { FileCode } from "@phosphor-icons/react";

export default function ScriptPanel() {
  return (
    <div className="script-panel" data-testid="script-panel">
      <div className="script-panel-toolbar">
        <div className="script-panel-toolbar-left">
          <FileCode size={14} className="script-panel-icon" />
          <span className="script-panel-title">Script</span>
        </div>
      </div>
      <div className="script-panel-content" data-testid="script-panel-content">
        <div className="script-panel-placeholder">
          <FileCode size={48} className="script-panel-placeholder-icon" />
          <p className="script-panel-placeholder-text">Open a script to edit</p>
          <button className="btn btn-connect script-panel-open-btn" data-testid="script-open-btn">
            Open...
          </button>
        </div>
      </div>
    </div>
  );
}
