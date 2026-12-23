// Which host OS is the webview running on, and what "the command modifier"
// means there (gh #233).
//
// Every non-macro default shortcut used to be `Cmd+…`, and `Cmd` is `metaKey` —
// the Super/Windows key on Linux and Windows, which the window manager grabs
// before the app ever sees it. Fourteen of twenty-three defaults were therefore
// dead on two of the three platforms Bothwire ships on.
//
// Detection is deliberately synchronous. Tauri's `os` plugin is async, and a
// shortcut table that is briefly wrong during startup is a shortcut table that
// misfires on the first keypress. The webview's own user-agent answers the same
// question with no await.

export type Platform = "macos" | "windows" | "linux";

function detect(): Platform {
  // `userAgentData` is the modern, unspoofed source; `platform`/`userAgent` are
  // the fallbacks for WebKitGTK and older WebView2.
  const nav: (Navigator & { userAgentData?: { platform?: string } }) | undefined =
    typeof navigator === "undefined" ? undefined : navigator;
  const hint = (
    nav?.userAgentData?.platform ||
    nav?.platform ||
    nav?.userAgent ||
    ""
  ).toLowerCase();

  if (hint.includes("mac")) return "macos";
  if (hint.includes("win")) return "windows";
  return "linux";
}

let cached: Platform | null = null;

/** The host platform, detected once. */
export function platform(): Platform {
  if (cached === null) cached = detect();
  return cached;
}

export function isMacOS(): boolean {
  return platform() === "macos";
}

/**
 * Override the detected platform. **Tests only** — production code should never
 * call this. Pass `null` to go back to detection.
 */
export function __setPlatformForTests(p: Platform | null): void {
  cached = p;
}

/**
 * The canonical token for "the command modifier" on this platform: `Cmd`
 * (metaKey) on macOS, `Ctrl` everywhere else.
 */
export function primaryModifier(): "Cmd" | "Ctrl" {
  return isMacOS() ? "Cmd" : "Ctrl";
}
