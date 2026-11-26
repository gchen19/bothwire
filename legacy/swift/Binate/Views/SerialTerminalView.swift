import SwiftUI
import SwiftTerm

/// A terminal view backed by a direct serial connection instead of a local process.
///
/// This bridges SwiftTerm's TerminalView (VT100/ANSI emulation) with our
/// SerialConnection for proper terminal rendering of serial port data.
/// The SerialConnection is owned by the parent (SessionContainerView) and
/// passed in, allowing the parent direct access for break, file send, etc.
struct SerialTerminalView: NSViewRepresentable {
    let connection: SerialConnection
    @ObservedObject var appearance = TerminalAppearance.shared
    var logger: SessionLogger?
    var hexStore: HexDataStore?
    var decoderEngine: DecoderEngine?
    var sessionHTMLLogger: CompanionLogger?
    var ansiConverter: ANSIHTMLConverter?
    var onDisconnected: ((Error?) -> Void)?
    var onTitleChanged: ((String) -> Void)?

    func makeCoordinator() -> Coordinator {
        Coordinator(
            connection: connection,
            logger: logger,
            hexStore: hexStore,
            decoderEngine: decoderEngine,
            sessionHTMLLogger: sessionHTMLLogger,
            ansiConverter: ansiConverter,
            onDisconnected: onDisconnected,
            onTitleChanged: onTitleChanged
        )
    }

    func makeNSView(context: Context) -> TerminalView {
        let terminalView = TerminalView(frame: .zero)
        context.coordinator.terminalView = terminalView

        // Apply appearance
        applyAppearance(to: terminalView)

        // Set up right-click context menu
        let menu = NSMenu()
        menu.addItem(NSMenuItem(title: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem(title: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem.separator())
        menu.addItem(NSMenuItem(title: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem.separator())
        menu.addItem(NSMenuItem(title: "Find…", action: Selector(("performFindPanelAction:")), keyEquivalent: ""))
        terminalView.menu = menu

        // Set up the terminal delegate for input
        terminalView.terminalDelegate = context.coordinator

        // Start the serial connection if not already connected
        if !connection.isConnected {
            context.coordinator.connect()
        }

        // Become first responder once added to window
        DispatchQueue.main.async {
            terminalView.window?.makeFirstResponder(terminalView)
        }

        return terminalView
    }

    func updateNSView(_ nsView: TerminalView, context: Context) {
        applyAppearance(to: nsView)
        context.coordinator.logger = logger
        context.coordinator.hexStore = hexStore
        context.coordinator.decoderEngine = decoderEngine
        context.coordinator.sessionHTMLLogger = sessionHTMLLogger
        context.coordinator.ansiConverter = ansiConverter
    }

    private func applyAppearance(to view: TerminalView) {
        view.font = appearance.nsFont
        view.nativeBackgroundColor = appearance.nsBackground
        view.nativeForegroundColor = appearance.nsForeground
        view.caretColor = appearance.nsCursor
        view.selectedTextBackgroundColor = appearance.nsSelection
    }

    class Coordinator: NSObject, TerminalViewDelegate {
        weak var terminalView: TerminalView?
        let connection: SerialConnection
        var logger: SessionLogger?
        var hexStore: HexDataStore?
        var decoderEngine: DecoderEngine?
        var sessionHTMLLogger: CompanionLogger?
        var ansiConverter: ANSIHTMLConverter?
        var onDisconnected: ((Error?) -> Void)?
        var onTitleChanged: ((String) -> Void)?

        init(connection: SerialConnection, logger: SessionLogger?,
             hexStore: HexDataStore?, decoderEngine: DecoderEngine?,
             sessionHTMLLogger: CompanionLogger?,
             ansiConverter: ANSIHTMLConverter?,
             onDisconnected: ((Error?) -> Void)?,
             onTitleChanged: ((String) -> Void)?) {
            self.connection = connection
            self.logger = logger
            self.hexStore = hexStore
            self.decoderEngine = decoderEngine
            self.sessionHTMLLogger = sessionHTMLLogger
            self.ansiConverter = ansiConverter
            self.onDisconnected = onDisconnected
            self.onTitleChanged = onTitleChanged
            super.init()

            connection.onDataReceived = { [weak self] data in
                // Route through decoder engine for ANSI colorization
                var feedData = data
                if let engine = self?.decoderEngine {
                    feedData = engine.processData(data, direction: .rx)
                }
                let slice = ArraySlice<UInt8>([UInt8](feedData))
                self?.terminalView?.feed(byteArray: slice)
                // Always log and hex original (un-colorized) bytes
                self?.logger?.log(data)
                self?.hexStore?.appendRX(data)
                // Session HTML log: convert ANSI to colored HTML
                if let converter = self?.ansiConverter, let htmlLog = self?.sessionHTMLLogger {
                    htmlLog.logRaw(converter.convert(data))
                }
            }

            connection.onDisconnected = { [weak self] error in
                self?.onDisconnected?(error)
            }
        }

        func connect() {
            do {
                try connection.connect()
            } catch {
                DispatchQueue.main.async { [weak self] in
                    self?.onDisconnected?(error)
                }
            }
        }

        // MARK: - TerminalViewDelegate

        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            let appearance = TerminalAppearance.shared
            var bytes = Data(data)

            // Replace bare CR (0x0D) with configured line ending
            if bytes == Data([0x0D]) {
                bytes = Data(appearance.serialLineEnding.bytes)
            }

            try? connection.send(bytes)
            hexStore?.appendTX(bytes)
            decoderEngine?.processData(bytes, direction: .tx)

            // Local echo: feed sent bytes back to the terminal
            if appearance.localEcho {
                let echoSlice = ArraySlice<UInt8>([UInt8](bytes))
                terminalView?.feed(byteArray: echoSlice)
            }
        }

        // TODO: Add user preference toggle to re-enable audible/visual bell
        func bell(source: TerminalView) {}

        func scrolled(source: TerminalView, position: Double) {}

        func setTerminalTitle(source: TerminalView, title: String) {
            DispatchQueue.main.async { [weak self] in
                self?.onTitleChanged?(title)
            }
        }

        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {}

        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}

        func clipboardCopy(source: TerminalView, content: Data) {
            if let string = String(data: content, encoding: .utf8) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(string, forType: .string)
            }
        }

        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}

        func requestOpenLink(source: TerminalView, link: String, params: [String : String]) {
            if let url = URL(string: link) {
                NSWorkspace.shared.open(url)
            }
        }
    }
}
