// swift-tools-version: 5.9

import PackageDescription

let package = Package(
    name: "MacTerm",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.3.0"),
    ],
    targets: [
        // CLI binary — compiles on macOS and Linux
        // Includes model sources directly (same as Xcode project sharing)
        .executableTarget(
            name: "macterm",
            dependencies: [
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
            ],
            path: ".",
            exclude: [
                "MacTerm/Models/FocusedValues.swift",
                "MacTerm/Models/TerminalAppearance.swift",
                "MacTerm/Models/SerialPortManager.swift",
                "MacTerm/Views",
                "MacTerm/MacTermApp.swift",
                "MacTerm/MacTerm.entitlements",
                "MacTerm/Assets.xcassets",
                "MacTermTests",
                "MacTermCLITests",
                "scripts",
                "docs",
                "python",
                "HomebrewFormula",
                "project.yml",
                "CLAUDE.md",
                "README.md",
                "LICENSE",
            ],
            sources: [
                "MacTerm/Models",
                "MacTermCLI",
            ]
        ),
    ]
)
