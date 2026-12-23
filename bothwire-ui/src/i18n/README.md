# Localization (i18n)

The Tauri frontend uses [react-i18next](https://react.i18next.com/). Strings live
in JSON catalogs under `src/i18n/locales/`, keyed by nested namespaces
(`settings.*`, `toolbar.*`, `sidebar.*`, …).

## How it works

- `src/i18n/index.ts` initializes i18next **synchronously** with the bundled
  catalogs (no async HTTP backend), so the first render — and unit tests — see
  real strings immediately.
- The active language is persisted in `AppSettings.language` (Rust:
  `src-tauri/src/settings.rs`, default `"en"`). On startup `App.tsx` reads it via
  `get_settings` and calls `setLanguage()`. The Settings panel language selector
  writes it back through `update_settings`.
- Components translate with the `useTranslation()` hook:
  ```tsx
  const { t } = useTranslation();
  return <span>{t("sidebar.title")}</span>;
  ```
- Interpolation: `t("sidebar.baud", { rate: session.baudRate })`.
- Pluralization (i18next JSON v4): define `key_one` / `key_other` and call with
  `{ count }`, e.g. `t("settings.rule", { count: p.rule_count })`.

## Adding a new locale

1. Copy `src/i18n/locales/en.json` to `src/i18n/locales/<code>.json` (e.g.
   `fr.json`) and translate every **value** — keep the keys identical to `en.json`.
2. In `src/i18n/index.ts`:
   - `import xx from "./locales/<code>.json";`
   - add `xx: { translation: xx }` to the `resources` map;
   - add `{ value: "<code>", label: "<Native name>" }` to `SUPPORTED_LOCALES`.
3. That's it — the new locale appears in Settings → Appearance → Language and is
   persisted automatically. `en` remains the fallback for any missing keys.

## Conventions

- Keep `en.json` the source of truth: add new keys there first, then mirror them
  into every other locale.
- Don't translate brand names (e.g. "Bothwire") or protocol acronyms that are
  universal (CTS/DSR/DCD, DTR/RTS, Hex, Modbus).
- Tests run against the default English catalog, so the English values must match
  the strings that test assertions expect.

## Conversion status

Localized so far: `App.tsx` (toolbar, welcome screen, line-ending selector),
`SettingsPanel.tsx` (incl. the language selector), `Sidebar.tsx`, `StatusBar.tsx`,
`AlertBanner.tsx`.

Still hard-coded English (follow-up): `ConnectionDialog.tsx`, `ProfileManager.tsx`,
`MacroEditor.tsx`, `MacroList.tsx`, `DecoderPane.tsx`, `HexView.tsx`,
`ScriptPanel.tsx`, `BatchScriptList.tsx`, `ModbusClientPanel.tsx`, `RouterView.tsx`,
`RouterStatusBar.tsx`, `TransferProgress.tsx`, `ContextMenu.tsx`,
`SegmentedControl.tsx`. Convert each by replacing literals with `t(...)` calls and
adding the keys to all locale catalogs.
