import { useEffect, useState } from "react";
import { THEME_EVENT } from "../theme";

/**
 * Returns a counter that increments whenever the app theme changes (gh #104).
 * Components that compute concrete colors from CSS tokens (e.g. via
 * `readToken`) use this as a memo/effect dependency so they re-read the tokens
 * after a dark↔light switch.
 */
export default function useThemeSignal(): number {
  const [signal, setSignal] = useState(0);
  useEffect(() => {
    const onChange = () => setSignal((n) => n + 1);
    window.addEventListener(THEME_EVENT, onChange);
    return () => window.removeEventListener(THEME_EVENT, onChange);
  }, []);
  return signal;
}
