import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./i18n";
import "./styles.css";

/**
 * Install the browser-dev IPC mock before React mounts (gh #246).
 *
 * Two guards, and both matter:
 *
 *  - `import.meta.env.DEV` is folded to a literal `false` by Vite in a
 *    production build, so this branch — and the dynamic `import()` inside it —
 *    is dropped entirely. The mock cannot reach a shipped bundle.
 *  - `__TAURI_INTERNALS__` is present whenever a real backend is behind the
 *    webview, so `tauri dev` keeps talking to Rust and only a plain browser
 *    gets fixtures.
 *
 * The import is dynamic and awaited because App's mount effect issues its first
 * `invoke` immediately; installing after render would let that call throw.
 */
async function boot() {
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installDevMocks } = await import("./devMocks");
    installDevMocks();
  }

  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>
  );
}

void boot();
