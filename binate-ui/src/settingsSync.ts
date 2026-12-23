import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppSettings } from "./components/SettingsPanel";

/**
 * Shared write path for `AppSettings`.
 *
 * The backend's `update_settings` command replaces the whole struct, so every
 * caller that wants to change one field has to send the *entire* settings
 * object back. Before this module each hook kept its own private cache of the
 * last-known settings, which meant a toolbar font-size change could clobber a
 * panel-visibility change written moments earlier by another hook (and vice
 * versa). One process-wide cache keeps every writer merging onto the same base.
 *
 * Two write modes:
 *  - {@link persistSettings} writes immediately (discrete user actions:
 *    font size, line ending, local echo).
 *  - {@link persistSettingsDebounced} coalesces rapid changes into a single
 *    disk write (panel toggles, which can be spammed from a keybinding).
 *
 * The cache starts empty; writes before the first {@link setCachedSettings}
 * are dropped rather than guessed at, so a failed/slow `get_settings` can never
 * overwrite the user's settings file with defaults.
 */

/** Debounce window for coalescing rapid toggles into one disk write. */
export const SETTINGS_WRITE_DEBOUNCE_MS = 200;

/**
 * Names this page as the writer. The backend broadcasts every save to every
 * window with its writer's origin on it, so the page can tell its own saves
 * from another window's.
 */
const ORIGIN = Math.random().toString(36).slice(2);

let cache: AppSettings | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;

/** The last-known full settings struct, or null before the first load. */
export function getCachedSettings(): AppSettings | null {
  return cache;
}

/**
 * Record an authoritative settings struct (from `get_settings`,
 * `update_settings`, or `reset_settings`) without writing it back to disk.
 */
export function setCachedSettings(s: AppSettings): void {
  cache = s;
}

function merge(patch: Partial<AppSettings>): AppSettings | null {
  if (!cache) return null;
  cache = { ...cache, ...patch };
  return cache;
}

/** The error of the latest save, or null if it worked. */
let saveError: string | null = null;
const saveErrorListeners = new Set<() => void>();

function setSaveError(error: string | null): void {
  if (error === saveError) return;
  saveError = error;
  saveErrorListeners.forEach((notify) => notify());
}

/** Why the latest save failed, or null if it worked. */
export function useSettingsSaveError(): string | null {
  return useSyncExternalStore(
    (notify) => {
      saveErrorListeners.add(notify);
      return () => saveErrorListeners.delete(notify);
    },
    () => saveError,
  );
}

/** Put the current save error away. The next failed save shows again. */
export function dismissSettingsSaveError(): void {
  setSaveError(null);
}

/** Send the cache to the backend. Never rejects: see {@link useSettingsSaveError}. */
function write(): Promise<void> {
  if (timer !== null) {
    clearTimeout(timer);
    timer = null;
  }
  if (!cache) return Promise.resolve();
  return invoke("update_settings", { newSettings: cache, origin: ORIGIN })
    .then(() => setSaveError(null))
    .catch((e: unknown) => {
      console.error("Failed to save settings:", e);
      setSaveError(e instanceof Error ? e.message : String(e));
    });
}

/** Persist a whole struct immediately, replacing the cached one. */
export function saveSettings(s: AppSettings): Promise<void> {
  cache = s;
  return write();
}

/**
 * Merge `patch` into the cached settings and persist immediately.
 * No-op (and no write) until the cache has been seeded.
 */
export function persistSettings(patch: Partial<AppSettings>): Promise<void> {
  if (!merge(patch)) return Promise.resolve();
  return write();
}

/**
 * Merge `patch` into the cached settings and persist after a short quiet
 * period, so rapid toggling produces one write instead of one per keystroke.
 * The flush always sends the *current* cache, so an interleaved
 * {@link persistSettings} call carries the debounced change along with it.
 */
export function persistSettingsDebounced(patch: Partial<AppSettings>): void {
  if (!merge(patch)) return;
  if (timer !== null) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    void write();
  }, SETTINGS_WRITE_DEBOUNCE_MS);
}

/**
 * The settings in a `settings-changed` broadcast, or null when this page wrote
 * them. Its own changes are already applied, and by the time the broadcast
 * arrives a newer one may be waiting to be written: applying the older struct
 * would undo it.
 */
export function settingsFromBroadcast(
  payload: AppSettings & { origin?: string | null },
): AppSettings | null {
  const { origin, ...settings } = payload;
  return origin === ORIGIN ? null : settings;
}

/** Write any pending debounced change right now. */
export function flushSettings(): Promise<void> {
  if (timer === null) return Promise.resolve();
  return write();
}

/** Test-only: drop the cache and any pending write. */
export function __resetSettingsSync(): void {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  cache = null;
  setSaveError(null);
}
