import SwiftUI

// MARK: - NSTextView wrapper for selectable, colored log output

/// Wraps an NSTextView to display script log messages with full text
/// selection, copy support (Cmd+C), and per-line coloring.
struct ScriptLogTextView: NSViewRepresentable {
    let messages: [ScriptServer.LogMessage]
    let autoScroll: Bool
    var backgroundColor: NSColor = .textBackgroundColor
    var defaultTextColor: NSColor = .labelColor

    func makeNSView(context: Context) -> NSScrollView {
        let textView = NSTextView()
        textView.isEditable = false
        textView.isSelectable = true
        textView.isRichText = true
        textView.backgroundColor = backgroundColor
        textView.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        textView.textContainerInset = NSSize(width: 8, height: 8)
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true

        let scrollView = NSScrollView()
        scrollView.documentView = textView
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        context.coordinator.textView = textView
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = context.coordinator.textView else { return }

        // Keep background in sync with appearance
        textView.backgroundColor = backgroundColor

        // Only rebuild when message count or default text color changes
        let newCount = messages.count
        let colorChanged = context.coordinator.lastTextColor != defaultTextColor
        guard newCount != context.coordinator.lastCount || colorChanged else { return }
        context.coordinator.lastCount = newCount
        context.coordinator.lastTextColor = defaultTextColor

        let attributed = NSMutableAttributedString()
        let defaultFont = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        let defaultParagraph = NSMutableParagraphStyle()
        defaultParagraph.lineSpacing = 2

        for msg in messages {
            // Icon prefix
            let icon: String
            let color: NSColor
            switch msg.level {
            case .info:    icon = "ℹ "; color = .systemBlue
            case .warning: icon = "⚠ "; color = .systemYellow
            case .error:   icon = "✘ "; color = .systemRed
            case .pass:    icon = "✔ "; color = .systemGreen
            case .fail:    icon = "✘ "; color = .systemRed
            case .stdout:  icon = "› "; color = .secondaryLabelColor
            case .stderr:  icon = "! "; color = .systemOrange
            }

            let iconAttr = NSAttributedString(string: icon, attributes: [
                .foregroundColor: color,
                .font: defaultFont,
                .paragraphStyle: defaultParagraph,
            ])

            let textColor: NSColor
            switch msg.level {
            case .error, .fail: textColor = .systemRed
            case .stderr: textColor = .systemOrange
            default: textColor = defaultTextColor
            }

            let textAttr = NSAttributedString(string: msg.text + "\n", attributes: [
                .foregroundColor: textColor,
                .font: defaultFont,
                .paragraphStyle: defaultParagraph,
            ])

            attributed.append(iconAttr)
            attributed.append(textAttr)
        }

        textView.textStorage?.setAttributedString(attributed)

        if autoScroll {
            textView.scrollToEndOfDocument(nil)
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    class Coordinator {
        weak var textView: NSTextView?
        var lastCount = 0
        var lastTextColor: NSColor?
    }
}
