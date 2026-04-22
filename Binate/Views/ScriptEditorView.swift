import SwiftUI
import AppKit

/// Regex-based Python syntax highlighter for NSTextView.
enum PythonSyntaxHighlighter {
    // MARK: - Color palette

    static let keywordColor = NSColor.systemPurple
    static let stringColor = NSColor.systemGreen
    static let commentColor = NSColor.systemGray
    static let numberColor = NSColor.systemOrange
    static let decoratorColor = NSColor.systemYellow
    static let builtinColor = NSColor.systemTeal
    static let defaultColor = NSColor.labelColor

    // MARK: - Patterns

    private static let keywords: Set<String> = [
        "False", "None", "True", "and", "as", "assert", "async", "await",
        "break", "class", "continue", "def", "del", "elif", "else", "except",
        "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "try", "while", "with", "yield",
    ]

    private static let builtins: Set<String> = [
        "print", "len", "range", "int", "str", "float", "list", "dict",
        "set", "tuple", "bool", "type", "isinstance", "hasattr", "getattr",
        "setattr", "open", "input", "enumerate", "zip", "map", "filter",
        "sorted", "reversed", "any", "all", "min", "max", "sum", "abs",
        "round", "repr", "super", "property", "staticmethod", "classmethod",
        "Exception", "ValueError", "TypeError", "KeyError", "IndexError",
        "RuntimeError", "StopIteration", "AttributeError", "ImportError",
        "FileNotFoundError", "OSError", "IOError",
    ]

    // Compiled regex patterns (compiled once, reused)
    private static let tripleDoubleStringRegex = try! NSRegularExpression(pattern: #"\"\"\"[\s\S]*?\"\"\""#, options: [])
    private static let tripleSingleStringRegex = try! NSRegularExpression(pattern: #"'''[\s\S]*?'''"#, options: [])
    private static let doubleStringRegex = try! NSRegularExpression(pattern: #""(?:[^"\\]|\\.)*""#, options: [])
    private static let singleStringRegex = try! NSRegularExpression(pattern: #"'(?:[^'\\]|\\.)*'"#, options: [])
    private static let commentRegex = try! NSRegularExpression(pattern: #"#[^\n]*"#, options: [])
    private static let decoratorRegex = try! NSRegularExpression(pattern: #"@\w+"#, options: [])
    private static let numberRegex = try! NSRegularExpression(pattern: #"\b(?:0[xXoObB][\da-fA-F_]+|\d[\d_]*\.?\d*(?:[eE][+-]?\d+)?)\b"#, options: [])
    private static let wordRegex = try! NSRegularExpression(pattern: #"\b\w+\b"#, options: [])

    /// Apply Python syntax highlighting to the given text storage.
    static func highlight(_ textStorage: NSTextStorage, font: NSFont) {
        let source = textStorage.string
        let fullRange = NSRange(location: 0, length: (source as NSString).length)

        textStorage.beginEditing()

        // Reset to default
        textStorage.addAttributes([
            .foregroundColor: defaultColor,
            .font: font,
        ], range: fullRange)

        // Track protected ranges (strings + comments) to avoid coloring keywords inside them
        var protectedRanges: [NSRange] = []

        // 1. Triple-quoted strings first (greedy)
        for regex in [tripleDoubleStringRegex, tripleSingleStringRegex] {
            for match in regex.matches(in: source, range: fullRange) {
                textStorage.addAttribute(.foregroundColor, value: stringColor, range: match.range)
                protectedRanges.append(match.range)
            }
        }

        // 2. Single-line strings
        for regex in [doubleStringRegex, singleStringRegex] {
            for match in regex.matches(in: source, range: fullRange) {
                guard !isProtected(match.range, by: protectedRanges) else { continue }
                textStorage.addAttribute(.foregroundColor, value: stringColor, range: match.range)
                protectedRanges.append(match.range)
            }
        }

        // 3. Comments
        for match in commentRegex.matches(in: source, range: fullRange) {
            guard !isProtected(match.range, by: protectedRanges) else { continue }
            textStorage.addAttribute(.foregroundColor, value: commentColor, range: match.range)
            protectedRanges.append(match.range)
        }

        // 4. Decorators
        for match in decoratorRegex.matches(in: source, range: fullRange) {
            guard !isProtected(match.range, by: protectedRanges) else { continue }
            textStorage.addAttribute(.foregroundColor, value: decoratorColor, range: match.range)
        }

        // 5. Numbers
        for match in numberRegex.matches(in: source, range: fullRange) {
            guard !isProtected(match.range, by: protectedRanges) else { continue }
            textStorage.addAttribute(.foregroundColor, value: numberColor, range: match.range)
        }

        // 6. Keywords and builtins (word boundaries)
        for match in wordRegex.matches(in: source, range: fullRange) {
            guard !isProtected(match.range, by: protectedRanges) else { continue }
            let word = (source as NSString).substring(with: match.range)
            if keywords.contains(word) {
                textStorage.addAttribute(.foregroundColor, value: keywordColor, range: match.range)
            } else if builtins.contains(word) {
                textStorage.addAttribute(.foregroundColor, value: builtinColor, range: match.range)
            }
        }

        textStorage.endEditing()
    }

    /// Check if a range overlaps any protected range.
    private static func isProtected(_ range: NSRange, by protected: [NSRange]) -> Bool {
        for p in protected {
            if NSIntersectionRange(range, p).length > 0 { return true }
        }
        return false
    }
}

// MARK: - ScriptEditorView

/// An editable Python code editor backed by NSTextView with syntax highlighting.
struct ScriptEditorView: NSViewRepresentable {
    @Binding var source: String
    @Binding var isEdited: Bool
    var font: NSFont = .monospacedSystemFont(ofSize: 12, weight: .regular)

    func makeNSView(context: Context) -> NSScrollView {
        let textView = NSTextView()
        textView.isEditable = true
        textView.isSelectable = true
        textView.isRichText = false
        textView.allowsUndo = true
        textView.usesFindBar = true
        textView.isIncrementalSearchingEnabled = true
        textView.backgroundColor = NSColor.textBackgroundColor
        textView.font = font
        textView.textContainerInset = NSSize(width: 8, height: 8)
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.delegate = context.coordinator

        // Line numbers via ruler view
        let scrollView = NSScrollView()
        scrollView.documentView = textView
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true

        context.coordinator.textView = textView

        // Set initial content
        textView.string = source
        PythonSyntaxHighlighter.highlight(textView.textStorage!, font: font)

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = context.coordinator.textView else { return }

        // Only update if source changed externally (not from user editing)
        if !context.coordinator.isUserEditing && textView.string != source {
            let selectedRanges = textView.selectedRanges
            textView.string = source
            PythonSyntaxHighlighter.highlight(textView.textStorage!, font: font)
            textView.selectedRanges = selectedRanges
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(source: $source, isEdited: $isEdited, font: font)
    }

    class Coordinator: NSObject, NSTextViewDelegate {
        var source: Binding<String>
        var isEdited: Binding<Bool>
        var font: NSFont
        weak var textView: NSTextView?
        var isUserEditing = false

        // Debounce highlighting
        private var highlightWorkItem: DispatchWorkItem?

        init(source: Binding<String>, isEdited: Binding<Bool>, font: NSFont) {
            self.source = source
            self.isEdited = isEdited
            self.font = font
        }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? NSTextView else { return }
            isUserEditing = true
            source.wrappedValue = textView.string
            isEdited.wrappedValue = true
            isUserEditing = false

            // Debounce syntax highlighting to avoid per-keystroke re-highlighting
            highlightWorkItem?.cancel()
            let workItem = DispatchWorkItem { [weak self, weak textView] in
                guard let self, let textView, let storage = textView.textStorage else { return }
                PythonSyntaxHighlighter.highlight(storage, font: self.font)
            }
            highlightWorkItem = workItem
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15, execute: workItem)
        }
    }
}
