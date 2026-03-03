import SwiftUI

// MARK: - Editable Placeholders

private let appDescription = "A native macOS USB/Serial terminal application"
private let websiteURL = "https://github.com/georgechen/MacTerm"

// MARK: - About View

struct AboutView: View {
    private var version: String {
        let short = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0"
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
        return "Version \(short) (\(build))"
    }

    private var copyright: String {
        Bundle.main.object(forInfoDictionaryKey: "NSHumanReadableCopyright") as? String ?? ""
    }

    var body: some View {
        VStack(spacing: 12) {
            if let nsImage = NSImage(named: "AppIcon") {
                Image(nsImage: nsImage)
                    .resizable()
                    .frame(width: 96, height: 96)
            }

            Text("MacTerm")
                .font(.system(size: 24, weight: .bold))

            Text(version)
                .font(.subheadline)
                .foregroundStyle(.secondary)

            Text(appDescription)
                .font(.subheadline)
                .multilineTextAlignment(.center)

            if !copyright.isEmpty {
                Text(copyright)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Button(websiteURL) {
                if let url = URL(string: websiteURL) {
                    NSWorkspace.shared.open(url)
                }
            }
            .buttonStyle(.link)
            .font(.caption)
        }
        .padding(32)
        .frame(width: 340)
        .fixedSize()
    }
}
