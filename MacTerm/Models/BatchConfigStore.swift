import Foundation

/// A single Python script entry in a batch configuration.
struct BatchScriptEntry: Identifiable, Codable, Hashable {
    var id = UUID()
    var relativePath: String   // e.g. "subfolder/test_01.py"
    var isSelected: Bool = true
}

/// Persisted configuration for batch script runs.
struct BatchConfig: Codable {
    var folderPath: String? = nil
    var scripts: [BatchScriptEntry] = []
    var stopOnFirstFailure: Bool = true
    var clearLogBetweenScripts: Bool = false
    var interScriptDelay: TimeInterval = 2.0
}

/// Persistence store for batch folder, script list, selection, and options.
/// Follows the ScriptStore/ProfileStore pattern: ObservableObject, JSON file,
/// `init(fileURL:)` for tests.
class BatchConfigStore: ObservableObject {
    @Published var config: BatchConfig = BatchConfig()
    @Published var stalePaths: [String] = []

    private let fileURL: URL

    init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let appDir = appSupport.appendingPathComponent("MacTerm", isDirectory: true)
        try? FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        self.fileURL = appDir.appendingPathComponent("batch-config.json")
        load()
        validateOnStartup()
    }

    init(fileURL: URL) {
        self.fileURL = fileURL
        load()
        validateOnStartup()
    }

    // MARK: - Folder Management

    /// Set a new folder, scan for .py files, and persist.
    func selectFolder(_ url: URL) {
        config.folderPath = url.standardizedFileURL.path
        config.scripts = []
        stalePaths = []
        rescanFolder()
        persist()
    }

    /// Clear folder and scripts, persist.
    func clearFolder() {
        config.folderPath = nil
        config.scripts = []
        stalePaths = []
        persist()
    }

    /// Rescan the folder for .py files, merging with existing entries.
    func rescanFolder() {
        guard let folderPath = config.folderPath else { return }
        let folderURL = URL(fileURLWithPath: folderPath).standardizedFileURL

        guard FileManager.default.fileExists(atPath: folderURL.path) else {
            stalePaths = config.scripts.map(\.relativePath)
            config.scripts = []
            config.folderPath = nil
            persist()
            return
        }

        // Update stored path to resolved/standardized form
        config.folderPath = folderURL.path

        // Discover all .py files recursively
        let folderPrefix = folderURL.path.hasSuffix("/") ? folderURL.path : folderURL.path + "/"
        var discoveredRelPaths = Set<String>()
        if let enumerator = FileManager.default.enumerator(
            at: folderURL,
            includingPropertiesForKeys: [.isRegularFileKey],
            options: [.skipsHiddenFiles]
        ) {
            for case let fileURL as URL in enumerator {
                if fileURL.pathExtension.lowercased() == "py" {
                    let stdPath = fileURL.standardizedFileURL.path
                    if stdPath.hasPrefix(folderPrefix) {
                        let relPath = String(stdPath.dropFirst(folderPrefix.count))
                        discoveredRelPaths.insert(relPath)
                    }
                }
            }
        }

        // Build merged list
        var merged: [BatchScriptEntry] = []
        var newStale: [String] = []

        // Preserve existing entries that still exist on disk
        for entry in config.scripts {
            if discoveredRelPaths.contains(entry.relativePath) {
                merged.append(entry)
            } else {
                newStale.append(entry.relativePath)
            }
        }

        // Append newly discovered files (sorted for determinism)
        let existingPaths = Set(config.scripts.map(\.relativePath))
        let newPaths = discoveredRelPaths.subtracting(existingPaths).sorted()
        for path in newPaths {
            merged.append(BatchScriptEntry(relativePath: path, isSelected: true))
        }

        config.scripts = merged
        stalePaths = newStale
        persist()
    }

    // MARK: - Script Management

    /// Remove a script entry by index.
    func removeScript(at index: Int) {
        guard config.scripts.indices.contains(index) else { return }
        config.scripts.remove(at: index)
        persist()
    }

    /// Move scripts (for onMove drag-reorder).
    func moveScripts(from source: IndexSet, to destination: Int) {
        // Manual implementation of move(fromOffsets:toOffset:) to avoid SwiftUI dependency
        var items = config.scripts
        let moved = source.map { items[$0] }
        // Remove from highest index first to preserve lower indices
        for index in source.sorted().reversed() {
            items.remove(at: index)
        }
        // Adjust destination for removed items before it
        let adjustedDest = destination - source.filter { $0 < destination }.count
        items.insert(contentsOf: moved, at: adjustedDest)
        config.scripts = items
        persist()
    }

    /// Toggle selection for a specific script entry.
    func setSelected(_ id: UUID, isSelected: Bool) {
        guard let index = config.scripts.firstIndex(where: { $0.id == id }) else { return }
        config.scripts[index].isSelected = isSelected
        persist()
    }

    /// Select all scripts.
    func selectAll() {
        for i in config.scripts.indices {
            config.scripts[i].isSelected = true
        }
        persist()
    }

    /// Deselect all scripts.
    func selectNone() {
        for i in config.scripts.indices {
            config.scripts[i].isSelected = false
        }
        persist()
    }

    // MARK: - Options

    func updateOptions(
        stopOnFirstFailure: Bool? = nil,
        clearLogBetweenScripts: Bool? = nil,
        interScriptDelay: TimeInterval? = nil
    ) {
        if let v = stopOnFirstFailure { config.stopOnFirstFailure = v }
        if let v = clearLogBetweenScripts { config.clearLogBetweenScripts = v }
        if let v = interScriptDelay { config.interScriptDelay = v }
        persist()
    }

    // MARK: - Conversion

    /// Convert selected entries to ScriptReference array for BatchScriptRunner.
    func selectedScriptReferences() -> [ScriptReference] {
        guard let folderPath = config.folderPath else { return [] }
        let folderURL = URL(fileURLWithPath: folderPath)

        return config.scripts
            .filter(\.isSelected)
            .map { entry in
                let url = folderURL.appendingPathComponent(entry.relativePath)
                let name = (entry.relativePath as NSString).deletingPathExtension
                    .replacingOccurrences(of: "/", with: " / ")
                return ScriptReference(name: name, url: url, lastOpened: Date())
            }
    }

    /// Convert stored options to BatchScriptRunner.BatchOptions.
    func batchOptions() -> BatchScriptRunner.BatchOptions {
        var opts = BatchScriptRunner.BatchOptions()
        opts.stopOnFirstFailure = config.stopOnFirstFailure
        opts.clearLogBetweenScripts = config.clearLogBetweenScripts
        opts.interScriptDelay = config.interScriptDelay
        return opts
    }

    // MARK: - Persistence

    private func validateOnStartup() {
        guard let folderPath = config.folderPath else { return }
        if FileManager.default.fileExists(atPath: folderPath) {
            rescanFolder()
        } else {
            stalePaths = config.scripts.map(\.relativePath)
            config.scripts = []
            config.folderPath = nil
            persist()
        }
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            config = try JSONDecoder().decode(BatchConfig.self, from: data)
        } catch {
            print("Failed to load batch config: \(error)")
            config = BatchConfig()
        }
    }

    private func persist() {
        do {
            let encoder = JSONEncoder()
            encoder.outputFormatting = .prettyPrinted
            let data = try encoder.encode(config)
            try data.write(to: fileURL, options: .atomic)
        } catch {
            print("Failed to save batch config: \(error)")
        }
    }
}
