import { describe, it, expect, vi, beforeEach, type Mock } from "vitest";
import type { ComponentProps } from "react";
import { render, screen, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import BatchScriptList, {
  BatchScriptEntry,
  BatchOptions,
} from "../components/BatchScriptList";

function makeEntries(
  paths: string[],
  override?: Partial<BatchScriptEntry>,
): BatchScriptEntry[] {
  return paths.map((p, i) => ({
    relativePath: p,
    absolutePath: `/abs/${p}`,
    isSelected: true,
    status: "pending",
    ...override,
  }));
}

const DEFAULT_OPTS: BatchOptions = { stopOnFailure: true, delaySec: 0 };

// Deriving the callback types from the component's own props means a changed
// prop signature breaks this file, rather than an untyped `vi.fn()` silently
// absorbing it (gh #249).
type ListProps = ComponentProps<typeof BatchScriptList>;

function renderList(overrides: {
  scripts?: BatchScriptEntry[];
  folderPath?: string | null;
  options?: BatchOptions;
  isBatchRunning?: boolean;
  onFolderChange?: Mock<ListProps["onFolderChange"]>;
  onScriptsChange?: Mock<ListProps["onScriptsChange"]>;
  onOptionsChange?: Mock<ListProps["onOptionsChange"]>;
  onRunBatch?: Mock<ListProps["onRunBatch"]>;
  onScriptDoubleClick?: Mock<ListProps["onScriptDoubleClick"]>;
} = {}) {
  const onFolderChange = overrides.onFolderChange ?? vi.fn<ListProps["onFolderChange"]>();
  const onScriptsChange = overrides.onScriptsChange ?? vi.fn<ListProps["onScriptsChange"]>();
  const onOptionsChange = overrides.onOptionsChange ?? vi.fn<ListProps["onOptionsChange"]>();
  const onRunBatch = overrides.onRunBatch ?? vi.fn<ListProps["onRunBatch"]>();
  const onScriptDoubleClick = overrides.onScriptDoubleClick ?? vi.fn<ListProps["onScriptDoubleClick"]>();
  return {
    ...render(
      <BatchScriptList
        folderPath={overrides.folderPath ?? null}
        scripts={overrides.scripts ?? []}
        options={overrides.options ?? DEFAULT_OPTS}
        isBatchRunning={overrides.isBatchRunning ?? false}
        onFolderChange={onFolderChange}
        onScriptsChange={onScriptsChange}
        onOptionsChange={onOptionsChange}
        onRunBatch={onRunBatch}
        onScriptDoubleClick={onScriptDoubleClick}
      />,
    ),
    handlers: {
      onFolderChange,
      onScriptsChange,
      onOptionsChange,
      onRunBatch,
      onScriptDoubleClick,
    },
  };
}

describe("BatchScriptList", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("shows the empty-folder placeholder when no folder is selected", () => {
    renderList();
    expect(
      screen.getByText("Open a folder to get started"),
    ).toBeInTheDocument();
    expect(
      (screen.getByTestId("batch-rescan-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("batch-run-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("shows 'No .py files' placeholder when the folder is empty", () => {
    renderList({ folderPath: "/tmp/empty", scripts: [] });
    expect(screen.getByText("No .py files found")).toBeInTheDocument();
  });

  it("renders a row per script with selection state", () => {
    renderList({
      folderPath: "/tmp/scripts",
      scripts: makeEntries(["a.py", "sub/b.py"]),
    });
    expect(screen.getByTestId("batch-row-0").textContent).toContain("a.py");
    expect(screen.getByTestId("batch-row-1").textContent).toContain("sub/b.py");
    expect(screen.getByText("2 / 2")).toBeInTheDocument();
  });

  it("toggling a row checkbox emits onScriptsChange with the flipped entry", () => {
    const onScriptsChange = vi.fn();
    renderList({
      folderPath: "/tmp/scripts",
      scripts: makeEntries(["a.py", "b.py"]),
      onScriptsChange,
    });

    fireEvent.click(screen.getByTestId("batch-row-checkbox-0"));
    expect(onScriptsChange).toHaveBeenCalledOnce();
    const next = onScriptsChange.mock.calls[0][0] as BatchScriptEntry[];
    expect(next[0].isSelected).toBe(false);
    expect(next[1].isSelected).toBe(true);
  });

  it("Run-selected fires onRunBatch with only selected entries + current options", () => {
    const onRunBatch = vi.fn();
    const scripts = makeEntries(["a.py", "b.py", "c.py"]);
    scripts[1].isSelected = false;
    renderList({
      folderPath: "/tmp/scripts",
      scripts,
      onRunBatch,
      options: { stopOnFailure: false, delaySec: 2.5 },
    });

    fireEvent.click(screen.getByTestId("batch-run-btn"));
    expect(onRunBatch).toHaveBeenCalledOnce();
    const [selected, opts] = onRunBatch.mock.calls[0];
    expect(selected.map((s: BatchScriptEntry) => s.relativePath)).toEqual([
      "a.py",
      "c.py",
    ]);
    expect(opts).toEqual({ stopOnFailure: false, delaySec: 2.5 });
  });

  it("Run is disabled while a batch is already running", () => {
    renderList({
      folderPath: "/tmp/scripts",
      scripts: makeEntries(["a.py"]),
      isBatchRunning: true,
    });
    expect(
      (screen.getByTestId("batch-run-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("opens the options popover and forwards stop-on-failure / delay edits", () => {
    const onOptionsChange = vi.fn();
    renderList({
      folderPath: "/tmp/scripts",
      scripts: makeEntries(["a.py"]),
      onOptionsChange,
    });

    fireEvent.click(screen.getByTestId("batch-options-btn"));
    expect(
      screen.getByTestId("batch-options-popover"),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("batch-option-stop-on-failure"));
    expect(onOptionsChange).toHaveBeenLastCalledWith({
      stopOnFailure: false,
      delaySec: 0,
    });

    fireEvent.change(screen.getByTestId("batch-option-delay"), {
      target: { value: "1.25" },
    });
    expect(onOptionsChange).toHaveBeenLastCalledWith({
      stopOnFailure: true,
      delaySec: 1.25,
    });
  });

  it("folder picker calls script_list_folder and pushes the result upstream", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/scripts");
    vi.mocked(invoke).mockResolvedValueOnce([
      {
        relativePath: "foo.py",
        absolutePath: "/tmp/scripts/foo.py",
        sizeBytes: 10,
        modifiedMs: 1,
      },
    ]);
    const onFolderChange = vi.fn();
    renderList({ onFolderChange });

    fireEvent.click(screen.getByTestId("batch-folder-btn"));

    await vi.waitFor(() => {
      expect(onFolderChange).toHaveBeenCalledOnce();
    });
    const [path, entries] = onFolderChange.mock.calls[0];
    expect(path).toBe("/tmp/scripts");
    expect(entries[0].relativePath).toBe("foo.py");
    expect(entries[0].isSelected).toBe(true);
    expect(entries[0].status).toBe("pending");
  });

  it("rescan preserves selection state for paths that still exist", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([
      {
        relativePath: "keep.py",
        absolutePath: "/abs/keep.py",
        sizeBytes: 1,
        modifiedMs: 1,
      },
      {
        relativePath: "new.py",
        absolutePath: "/abs/new.py",
        sizeBytes: 1,
        modifiedMs: 1,
      },
    ]);
    const onScriptsChange = vi.fn();
    const existing = makeEntries(["keep.py", "gone.py"]);
    existing[0].isSelected = false; // explicitly deselected — should survive
    renderList({
      folderPath: "/tmp",
      scripts: existing,
      onScriptsChange,
    });

    fireEvent.click(screen.getByTestId("batch-rescan-btn"));
    await vi.waitFor(() => expect(onScriptsChange).toHaveBeenCalledOnce());
    const next = onScriptsChange.mock.calls[0][0] as BatchScriptEntry[];
    expect(next.map((s) => s.relativePath)).toEqual(["keep.py", "new.py"]);
    expect(next[0].isSelected).toBe(false); // preserved
    expect(next[1].isSelected).toBe(true); // new default
  });

  it("status dots reflect the per-row status", () => {
    const scripts = makeEntries(["a.py", "b.py", "c.py", "d.py"]);
    scripts[0].status = "passed";
    scripts[1].status = "failed";
    scripts[2].status = "running";
    scripts[3].status = "skipped";
    renderList({ folderPath: "/tmp", scripts });

    expect(
      screen.getByTestId("batch-row-0").querySelector(".status-passed"),
    ).not.toBeNull();
    expect(
      screen.getByTestId("batch-row-1").querySelector(".status-failed"),
    ).not.toBeNull();
    expect(
      screen.getByTestId("batch-row-2").querySelector(".status-running"),
    ).not.toBeNull();
    expect(
      screen.getByTestId("batch-row-3").querySelector(".status-skipped"),
    ).not.toBeNull();
  });

  it("Select All / Select None flip all checkboxes in one change", () => {
    const onScriptsChange = vi.fn();
    const scripts = makeEntries(["a.py", "b.py"]);
    scripts[0].isSelected = false;
    renderList({
      folderPath: "/tmp",
      scripts,
      onScriptsChange,
    });

    fireEvent.click(screen.getByText("Select All"));
    expect(
      (onScriptsChange.mock.calls[0][0] as BatchScriptEntry[]).every(
        (s) => s.isSelected,
      ),
    ).toBe(true);

    fireEvent.click(screen.getByText("Select None"));
    expect(
      (onScriptsChange.mock.calls[1][0] as BatchScriptEntry[]).every(
        (s) => !s.isSelected,
      ),
    ).toBe(true);
  });

  it("drag-and-drop reorders the list", () => {
    const onScriptsChange = vi.fn();
    renderList({
      folderPath: "/tmp",
      scripts: makeEntries(["a.py", "b.py", "c.py"]),
      onScriptsChange,
    });

    const first = screen.getByTestId("batch-row-0");
    const third = screen.getByTestId("batch-row-2");

    // jsdom doesn't fully implement DataTransfer; use a fake.
    const dt = {
      effectAllowed: "",
      dropEffect: "",
      setData: vi.fn(),
      getData: () => "0",
    };
    fireEvent.dragStart(first, { dataTransfer: dt });
    fireEvent.dragOver(third, { dataTransfer: dt });
    fireEvent.drop(third, { dataTransfer: dt });

    expect(onScriptsChange).toHaveBeenCalled();
    const next = onScriptsChange.mock.calls[0][0] as BatchScriptEntry[];
    expect(next.map((s) => s.relativePath)).toEqual([
      "b.py",
      "c.py",
      "a.py",
    ]);
  });

  it("double-click invokes onScriptDoubleClick with the entry", () => {
    const onScriptDoubleClick = vi.fn();
    renderList({
      folderPath: "/tmp",
      scripts: makeEntries(["a.py"]),
      onScriptDoubleClick,
    });
    fireEvent.doubleClick(screen.getByTestId("batch-row-0"));
    expect(onScriptDoubleClick).toHaveBeenCalledOnce();
    expect(onScriptDoubleClick.mock.calls[0][0].relativePath).toBe("a.py");
  });
});
