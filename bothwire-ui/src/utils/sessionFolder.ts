// The folder a shell or SSH session is in, as part of what the session is called
// on screen (gh #445). The backend decides which folder that is
// (`shell_folder.rs`); this reads OSC 7 for it and makes the label.

import type { SessionInfo } from "../components/Sidebar";

/** As the backend sends it. Safe to show: it has no control characters. */
export interface SessionFolder {
  /** In full. */
  path: string;
  /** With `~` for the user's home folder. */
  label: string;
  /** The other computer it is on, if one was named. */
  host?: string;
}

/** Longer than any path with every byte percent-encoded. */
const OSC7_MAX_LENGTH = 16384;

/** What OSC 7 says (`file://host/path`, percent-encoded), or null if that is malformed. */
export function parseOsc7(data: string): { host: string; path: string } | null {
  if (data.length > OSC7_MAX_LENGTH) return null;
  const match = /^file:\/\/([^/]*)(\/.*)$/is.exec(data);
  if (!match) return null;
  try {
    const path = decodeURIComponent(match[2]);
    // Windows: `file:///C:/Users/x`.
    const windows = /^\/([A-Za-z]:)(?=[\\/]|$)(.*)$/s.exec(path);
    return {
      host: decodeURIComponent(match[1]),
      path: windows ? windows[1] + (windows[2] || "/").replaceAll("/", "\\") : path,
    };
  } catch {
    return null;
  }
}

/** Room for a folder in a tab (px), as `styles.css` lays it out. */
export const TAB_FOLDER_ROOM = 135;
/** What the mark of a session that a client uses takes from that (px). */
export const DRIVEN_MARK_ROOM = 21;

let canvas: CanvasRenderingContext2D | null | undefined;

/** How wide a label is (px). Counting characters is not enough: capitals and
 *  Chinese take up to twice the room of `src`. */
function labelWidth(text: string): number {
  if (canvas === undefined) {
    canvas = document.createElement("canvas").getContext("2d");
    if (canvas) canvas.font = `500 12px ${getComputedStyle(document.body).fontFamily}`;
  }
  // Without a canvas (in jsdom): about the average.
  return canvas ? canvas.measureText(text).width : text.length * 7;
}

/** Leave out folders on the left, so that the last one can be read: `…/firmware/src`. */
export function shortFolder(folder: string, room: number): string {
  if (labelWidth(folder) <= room) return folder;
  // A backslash can be part of a name, except on Windows.
  const parts = folder.split(/^([A-Za-z]:|~)\\/.test(folder) ? /(?=\\)/ : /(?=\/)/);
  let short = parts.pop() ?? "";
  if (short.length === 1) short = (parts.pop() ?? "") + short; // The path ends in a slash.
  while (parts.length > 0 && labelWidth(`…${parts[parts.length - 1]}${short}`) <= room) {
    short = parts.pop() + short;
  }
  return parts.length > 0 ? `…${short}` : short;
}

export interface SessionLabel {
  /** The user's name for the session, or its port or host. Empty for a shell in a known folder. */
  name: string;
  /** The folder, shortened. Empty if there is none, or if the user gave a name. */
  folder: string;
  /** Both, where there is one line of plain text. */
  text: string;
  /** With the folder in full, for tooltips and screen readers. */
  full: string;
}

/** What to call a session. A name from the user always wins. */
export function sessionLabel(
  { sessionType, portName, customName, folder }: SessionInfo,
  room = TAB_FOLDER_ROOM
): SessionLabel {
  const own = customName || portName;
  if (!folder) return { name: own, folder: "", text: own, full: own };
  const full = `${own} — ${folder.host ? `${folder.host}:` : ""}${folder.path}`;
  if (customName) return { name: own, folder: "", text: own, full };
  // An SSH session is named after its host, a shell only where an `ssh` in it went.
  const name = sessionType === "shell" ? folder.host ?? "" : portName;
  const short = shortFolder(folder.label, room);
  return { name, folder: short, text: name ? `${name} ${short}` : short, full };
}
