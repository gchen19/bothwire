import "@testing-library/jest-dom/vitest";
import { vi } from "vitest";

// Initialize i18n synchronously so components using `useTranslation` render
// real (English, the default locale) strings in tests instead of raw keys.
import "../i18n";

// Polyfill ResizeObserver for jsdom
global.ResizeObserver = class ResizeObserver {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
  constructor(_callback: ResizeObserverCallback) {}
};

// jsdom 29 under vitest exposes a half-initialized localStorage (it logs
// "--localstorage-file was provided without a valid path"); methods like
// clear() are missing, so any test that resets storage throws
// "localStorage.clear is not a function". Replace it with a complete in-memory
// Storage so the full Web Storage API is available and each test can reset to a
// clean slate. (See gh #45.)
const makeStorage = (): Storage => {
  const store = new Map<string, string>();
  return {
    get length() {
      return store.size;
    },
    clear: () => store.clear(),
    getItem: (key: string) => (store.has(key) ? store.get(key)! : null),
    key: (index: number) => Array.from(store.keys())[index] ?? null,
    removeItem: (key: string) => {
      store.delete(key);
    },
    setItem: (key: string, value: string) => {
      store.set(key, String(value));
    },
  } as Storage;
};
for (const prop of ["localStorage", "sessionStorage"]) {
  Object.defineProperty(globalThis, prop, {
    value: makeStorage(),
    configurable: true,
    writable: true,
  });
}

// Mock @tauri-apps/api/core
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue([]),
}));

// Mock @tauri-apps/api/event
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

// Mock @tauri-apps/plugin-dialog
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
  save: vi.fn().mockResolvedValue(null),
}));
