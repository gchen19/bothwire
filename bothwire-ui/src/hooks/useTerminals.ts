import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal, type ITerminalOptions } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { xtermTheme } from "../theme";
import { parseOsc7 } from "../utils/sessionFolder";

/** A listing full of prompts can hold thousands of folders. Report only the last
 *  one that came in this many ms. */
const FOLDER_REPORT_MS = 100;

interface SessionTerminal {
  term: Terminal;
  fit: FitAddon;
  /** This terminal's own box inside the shared container. */
  host: HTMLDivElement;
  opened: boolean;
  /** Set by the device or shell with an OSC escape sequence. */
  title: string;
  /** From OSC 7, not reported yet. */
  folder: { host: string; path: string } | null;
}

interface UseTerminalsArgs {
  /** Every open session. A terminal is disposed when its id leaves this list. */
  sessionIds: string[];
  /** The session whose terminal is on screen, or null when none is. */
  shownId: string | null;
  /** What to show in a session's terminal when the user types `data` into it,
   *  or null for nothing. Never reaches the device, hex view or log. */
  echo: (sessionId: string, data: string) => string | null;
}

/**
 * One xterm per session (gh #358).
 *
 * There used to be one for the whole window: output from a session that was not
 * selected was thrown away, and what was typed went to whichever session the
 * backend thought was active. Here a single listener, up for the life of the
 * window, writes each chunk to the terminal of the session it names, on screen
 * or not, and each terminal sends what is typed into it to its own session.
 *
 * A terminal is created by its first output or by being shown, whichever is
 * first. Output can come first: the backend starts reading a port before the
 * window has heard of the session, and a device that talks as its port opens
 * would otherwise lose the start of its boot log. xterm keeps what is written
 * before `open()`, so a terminal is opened only when first shown, in a box that
 * has a size to fit.
 *
 * `containerRef` must stay mounted: the boxes are appended to it here, outside
 * React's tree (gh #238).
 */
export default function useTerminals({ sessionIds, shownId, echo }: UseTerminalsArgs) {
  const containerRef = useRef<HTMLDivElement>(null);
  const terminals = useRef(new Map<string, SessionTerminal>());
  const listed = useRef(new Set<string>());
  /** Sessions that are gone, so output still in flight doesn't revive one. */
  const closed = useRef(new Set<string>());
  const shownRef = useRef(shownId);
  const windowTitle = useRef(document.title);
  const options = useRef<ITerminalOptions>({
    cursorBlink: true,
    fontFamily: "'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace",
    fontSize: 14,
    scrollback: 10000,
  });

  const echoRef = useRef(echo);
  useLayoutEffect(() => {
    echoRef.current = echo;
  });

  const showTitle = useCallback((title: string) => {
    document.title = title ? `Bothwire — ${title}` : windowTitle.current;
  }, []);

  const terminalFor = useCallback(
    (id: string): SessionTerminal | null => {
      const existing = terminals.current.get(id);
      if (existing) return existing;
      if (closed.current.has(id)) return null;

      const term = new Terminal({ theme: xtermTheme(), ...options.current });
      const fit = new FitAddon();
      term.loadAddon(fit);
      const host = document.createElement("div");
      host.className = "terminal-host";
      host.style.display = "none";
      const entry: SessionTerminal = { term, fit, host, opened: false, title: "", folder: null };

      term.onData((data) => {
        const shown = echoRef.current(id, data);
        if (shown !== null) term.write(shown);
        invoke("send_data", { data, sessionId: id }).catch(() => {});
      });
      term.onTitleChange((title) => {
        if (!title) return;
        entry.title = title;
        if (shownRef.current === id) showTitle(title);
      });
      // OSC 7: the folder of a shell (gh #445). The backend ignores it from a
      // device, and knows whether it comes from the shell or an ssh in it.
      term.parser.registerOscHandler(7, (data) => {
        const folder = parseOsc7(data);
        if (!folder) return true;
        if (!entry.folder) {
          setTimeout(() => {
            const last = entry.folder;
            entry.folder = null;
            if (last) invoke("report_folder", { sessionId: id, ...last }).catch(() => {});
          }, FOLDER_REPORT_MS);
        }
        entry.folder = folder;
        return true;
      });
      // A PTY has to know its size, or full-screen programs draw to the wrong one.
      term.onResize(({ cols, rows }) => {
        invoke("resize_terminal", { cols, rows, sessionId: id }).catch(() => {});
      });

      terminals.current.set(id, entry);
      return entry;
    },
    [showTitle]
  );

  const fitShown = useCallback(() => {
    const entry = shownRef.current ? terminals.current.get(shownRef.current) : undefined;
    // In a hidden container xterm would fit to a few columns and rewrap.
    if (entry?.opened && entry.host.clientWidth > 0 && entry.host.clientHeight > 0) {
      entry.fit.fit();
    }
  }, []);

  // Route output for the life of the window: a listener that came and went with
  // the selection lost whatever arrived while it was being replaced.
  useEffect(() => {
    const unlisten = listen<{ sessionId: string; data: string }>("serial-rx", (event) => {
      const { sessionId, data } = event.payload;
      terminalFor(sessionId)?.term.write(data);
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, [terminalFor]);

  useEffect(() => {
    const open = new Set(sessionIds);
    for (const id of open) closed.current.delete(id);
    for (const id of listed.current) {
      if (open.has(id)) continue;
      closed.current.add(id);
      const entry = terminals.current.get(id);
      if (!entry) continue;
      entry.term.dispose();
      entry.host.remove();
      terminals.current.delete(id);
    }
    listed.current = open;
  }, [sessionIds]);

  // Layout effect, so a switch never paints one session's name over another's
  // output.
  useLayoutEffect(() => {
    shownRef.current = shownId;
    const container = containerRef.current;
    const entry = shownId ? terminalFor(shownId) : null;
    for (const other of terminals.current.values()) {
      if (other !== entry) other.host.style.display = "none";
    }
    showTitle(entry?.title ?? "");
    if (!entry || !container) return;

    entry.host.style.display = "";
    if (!entry.opened) {
      container.appendChild(entry.host);
      entry.term.open(entry.host);
      entry.opened = true;
      // The backend may hold another size (a reloaded window reattaching to a
      // running shell), and `onResize` only reports changes.
      const { cols, rows } = entry.term;
      invoke("resize_terminal", { cols, rows, sessionId: shownId }).catch(() => {});
    }
    fitShown();
  }, [shownId, terminalFor, fitShown, showTitle]);

  useEffect(() => {
    if (!containerRef.current) return;
    const observer = new ResizeObserver(fitShown);
    observer.observe(containerRef.current);
    return () => observer.disconnect();
  }, [fitShown]);

  useEffect(() => {
    const all = terminals.current;
    return () => {
      for (const { term, host } of all.values()) {
        term.dispose();
        host.remove();
      }
      all.clear();
    };
  }, []);

  /** Change options on every terminal, those not created yet included. */
  const setOptions = useCallback(
    (patch: ITerminalOptions) => {
      Object.assign(options.current, patch);
      for (const { term } of terminals.current.values()) Object.assign(term.options, patch);
      // Font metrics change the cell size.
      fitShown();
    },
    [fitShown]
  );

  const writeln = useCallback((id: string, text: string) => {
    terminals.current.get(id)?.term.writeln(text);
  }, []);

  const clear = useCallback((id: string) => {
    terminals.current.get(id)?.term.clear();
  }, []);

  const focus = useCallback((id: string) => {
    terminals.current.get(id)?.term.focus();
  }, []);

  return { containerRef, setOptions, writeln, clear, focus };
}
