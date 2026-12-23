import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import en from "./locales/en.json";
import es from "./locales/es.json";

/**
 * Supported UI locales. The `value` is what gets persisted in AppSettings
 * (`settings.language`) and passed to `i18n.changeLanguage`; `label` is the
 * human-readable name shown in the Settings language selector (deliberately in
 * the language's own script so users can recognise it regardless of the current
 * UI language).
 *
 * To add a new locale:
 *   1. Create `src/i18n/locales/<code>.json` (copy `en.json`, translate values).
 *   2. `import` it above and add it to the `resources` map below.
 *   3. Add an entry to this array.
 * See `src/i18n/README.md` for the full guide.
 */
export const SUPPORTED_LOCALES: { value: string; label: string }[] = [
  { value: "en", label: "English" },
  { value: "es", label: "Español" },
];

export const DEFAULT_LOCALE = "en";

// Initialize synchronously with bundled resources (no async backend), so the
// very first render — and unit tests that render components without awaiting an
// init promise — already see translated strings.
i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    es: { translation: es },
  },
  lng: DEFAULT_LOCALE,
  fallbackLng: DEFAULT_LOCALE,
  interpolation: {
    // React already escapes values, so disable i18next's own escaping.
    escapeValue: false,
  },
  returnNull: false,
});

/**
 * Switch the active UI language. Unknown codes fall back to the default locale
 * so a stale/garbage persisted value never leaves the UI untranslated.
 */
export function setLanguage(code: string | undefined | null): void {
  const known = SUPPORTED_LOCALES.some((l) => l.value === code);
  const next = known ? (code as string) : DEFAULT_LOCALE;
  // Every settings change comes through here, and i18next re-renders the whole
  // UI even when the language is the one it already has.
  if (next !== i18n.language) void i18n.changeLanguage(next);
}

export default i18n;
