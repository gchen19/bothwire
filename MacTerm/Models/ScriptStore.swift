import Foundation

/// A reference to a Python script file on disk.
struct ScriptReference: Identifiable, Codable, Hashable {
    var id = UUID()
    var name: String
    var url: URL
    var lastOpened: Date
    var isFavorite: Bool = false
}

/// Persists script references to disk as JSON. Follows MacroStore pattern.
class ScriptStore: ObservableObject {
    @Published var scripts: [ScriptReference] = []

    private let fileURL: URL

    init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let appDir = appSupport.appendingPathComponent("MacTerm", isDirectory: true)
        try? FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        self.fileURL = appDir.appendingPathComponent("scripts.json")
        load()
    }

    init(fileURL: URL) {
        self.fileURL = fileURL
        load()
    }

    /// Add or update a script reference. Updates lastOpened if already present.
    func add(_ url: URL, name: String? = nil) {
        let displayName = name ?? url.deletingPathExtension().lastPathComponent
        if let index = scripts.firstIndex(where: { $0.url == url }) {
            scripts[index].lastOpened = Date()
            scripts[index].name = displayName
        } else {
            let ref = ScriptReference(name: displayName, url: url, lastOpened: Date())
            scripts.append(ref)
        }
        persist()
    }

    /// Remove a script reference by ID.
    func delete(_ ref: ScriptReference) {
        scripts.removeAll { $0.id == ref.id }
        persist()
    }

    /// Remove a script reference by URL.
    func delete(url: URL) {
        scripts.removeAll { $0.url == url }
        persist()
    }

    /// Toggle favorite status.
    func toggleFavorite(_ ref: ScriptReference) {
        guard let index = scripts.firstIndex(where: { $0.id == ref.id }) else { return }
        scripts[index].isFavorite.toggle()
        persist()
    }

    /// Returns scripts sorted by lastOpened (most recent first).
    var recentScripts: [ScriptReference] {
        scripts.sorted { $0.lastOpened > $1.lastOpened }
    }

    /// Touch a script's lastOpened to mark it as recently used.
    func touch(_ ref: ScriptReference) {
        guard let index = scripts.firstIndex(where: { $0.id == ref.id }) else { return }
        scripts[index].lastOpened = Date()
        persist()
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            scripts = try JSONDecoder().decode([ScriptReference].self, from: data)
        } catch {
            print("Failed to load scripts: \(error)")
        }
    }

    private func persist() {
        do {
            let data = try JSONEncoder().encode(scripts)
            try data.write(to: fileURL, options: .atomic)
        } catch {
            print("Failed to save scripts: \(error)")
        }
    }
}
