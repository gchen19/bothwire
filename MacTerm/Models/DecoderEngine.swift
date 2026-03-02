import Foundation
import Combine

/// Per-session engine that routes data through active decoders.
///
/// - Populates `messages` for the decoder pane
/// - Returns ANSI-colorized data for terminal injection
/// - Caps messages at `maxMessages` to prevent unbounded growth
class DecoderEngine: ObservableObject {
    @Published var messages: [DecodedMessage] = []
    @Published var isPaused = false
    /// When false, ANSI injection is suppressed (decoder view closed).
    var ansiInjectionActive = false

    /// Callbacks fired when new messages are decoded. Keyed by UUID for removal.
    var messagesDecodedObservers: [UUID: ([DecodedMessage]) -> Void] = [:]

    var maxMessages = 10_000

    private var decoders: [ProtocolDecoderType] = []
    private var configs: [String: DecoderConfig] = [:]
    private var store: DecoderStore?

    // MARK: - Setup

    /// Configure the engine with a decoder store. Call on appear / config change.
    func configure(with store: DecoderStore) {
        self.store = store
        rebuildDecoders()
    }

    /// Rebuild the decoder list from the store.
    func rebuildDecoders() {
        guard let store = store else { return }
        decoders = store.buildDecoders()
        configs = Dictionary(uniqueKeysWithValues: decoders.map { ($0.decoderID, store.config(for: $0.decoderID)) })
    }

    // MARK: - Data Processing

    /// Process incoming/outgoing data through all active decoders.
    ///
    /// - Parameters:
    ///   - data: Raw bytes from the serial connection
    ///   - direction: TX or RX
    /// - Returns: Optionally ANSI-colorized data for terminal display, or the original data if no colorization applies
    @discardableResult
    func processData(_ data: Data, direction: DataDirection) -> Data {
        var ansiResult: Data?

        for decoder in decoders {
            let config = configs[decoder.decoderID] ?? DecoderConfig(id: decoder.decoderID, enabled: false)
            guard config.enabled else { continue }

            // Decode for the pane
            let newMessages = decoder.decode(data, direction: direction)
            if !isPaused && !newMessages.isEmpty {
                for observer in messagesDecodedObservers.values { observer(newMessages) }
                DispatchQueue.main.async { [weak self] in
                    guard let self = self else { return }
                    self.messages.append(contentsOf: newMessages)
                    self.trimMessages()
                }
            }

            // ANSI colorize for the terminal (first decoder that produces output wins)
            if ansiResult == nil && ansiInjectionActive && config.ansiInjectionEnabled && decoder.supportsANSIInjection {
                if let colorized = decoder.colorize(data, direction: direction) {
                    ansiResult = colorized
                }
            }
        }

        return ansiResult ?? data
    }

    // MARK: - Controls

    func clear() {
        messages.removeAll()
    }

    func resetDecoders() {
        for decoder in decoders {
            decoder.reset()
        }
        messages.removeAll()
    }

    // MARK: - Queries

    /// Returns decoder IDs that are currently enabled.
    var enabledDecoderIDs: Set<String> {
        Set(configs.filter { $0.value.enabled }.map(\.key))
    }

    /// Returns all registered decoder names for filtering.
    var decoderNames: [String] {
        decoders.map(\.name)
    }

    /// Returns ID and name for each registered decoder (for CLI/scripting).
    var decoderInfo: [(id: String, name: String)] {
        decoders.map { (id: $0.decoderID, name: $0.name) }
    }

    // MARK: - Private

    private func trimMessages() {
        if messages.count > maxMessages {
            let excess = messages.count - maxMessages
            messages.removeFirst(excess)
        }
    }
}
