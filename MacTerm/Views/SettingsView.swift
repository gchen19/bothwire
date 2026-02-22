import SwiftUI

struct SettingsView: View {
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var selectedThemeID: String?

    private let availableFonts: [String] = {
        NSFontManager.shared.availableFontFamilies
            .filter { name in
                guard let font = NSFont(name: name, size: 14) else { return false }
                return font.isFixedPitch
            }
            .sorted()
    }()

    var body: some View {
        TabView {
            appearanceTab
                .tabItem {
                    Label("Appearance", systemImage: "paintbrush")
                }
        }
        .frame(width: 480, height: 420)
    }

    // MARK: - Appearance Tab

    private var appearanceTab: some View {
        Form {
            // Theme presets
            Section("Theme") {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 12) {
                        ForEach(TerminalAppearance.themes) { theme in
                            themePreview(theme)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }

            // Custom colors
            Section("Colors") {
                ColorPicker("Background", selection: $appearance.backgroundColor, supportsOpacity: false)
                ColorPicker("Default Text", selection: $appearance.defaultTextColor, supportsOpacity: false)
                ColorPicker("Cursor", selection: $appearance.cursorColor, supportsOpacity: false)
                ColorPicker("Selection", selection: $appearance.selectionColor, supportsOpacity: false)

                Text("ANSI color sequences from connected devices are always displayed correctly regardless of these settings.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            // Font
            Section("Font") {
                Picker("Family", selection: $appearance.fontName) {
                    ForEach(availableFonts, id: \.self) { name in
                        Text(name).tag(name)
                    }
                }

                HStack {
                    Text("Size")
                    Slider(value: $appearance.fontSize, in: 8...32, step: 1)
                    Text("\(Int(appearance.fontSize)) pt")
                        .monospacedDigit()
                        .frame(width: 44, alignment: .trailing)
                }
            }

            // Preview
            Section("Preview") {
                preview
            }
        }
        .formStyle(.grouped)
        .padding()
    }

    // MARK: - Theme Preview Tile

    private func themePreview(_ theme: TerminalAppearance.Theme) -> some View {
        Button {
            appearance.applyTheme(theme)
            selectedThemeID = theme.id
        } label: {
            VStack(spacing: 4) {
                RoundedRectangle(cornerRadius: 6)
                    .fill(theme.background)
                    .frame(width: 80, height: 50)
                    .overlay {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("$ ls")
                                .foregroundStyle(theme.foreground)
                            Text("file.txt")
                                .foregroundStyle(theme.cursor)
                        }
                        .font(.system(size: 10, design: .monospaced))
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(selectedThemeID == theme.id ? Color.accentColor : .clear, lineWidth: 2)
                    )
                Text(theme.name)
                    .font(.caption2)
            }
        }
        .buttonStyle(.plain)
    }

    // MARK: - Live Preview

    private var preview: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 6)
                .fill(appearance.backgroundColor)
            VStack(alignment: .leading, spacing: 3) {
                Text("$ echo \"Hello, MacTerm!\"")
                    .foregroundStyle(appearance.defaultTextColor)
                Text("Hello, MacTerm!")
                    .foregroundStyle(appearance.defaultTextColor)
                HStack(spacing: 0) {
                    Text("$ ")
                        .foregroundStyle(appearance.defaultTextColor)
                    RoundedRectangle(cornerRadius: 1)
                        .fill(appearance.cursorColor)
                        .frame(width: appearance.fontSize * 0.6, height: appearance.fontSize * 1.2)
                }
            }
            .font(.custom(appearance.fontName, size: appearance.fontSize, relativeTo: .body))
            .padding(10)
        }
        .frame(height: 90)
    }
}
