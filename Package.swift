// swift-tools-version: 5.9

import PackageDescription

let modelExcludes = [
    "FocusedValues.swift",
    "TerminalAppearance.swift",
    "SerialPortManager.swift",
]

let testExcludes = [
    // GUI-only tests
    "TerminalAppearanceTests.swift",
    "DragDropTests.swift",
    "DragDropFixtures.swift",
    "AppControlServerTests.swift",
    "DecoderSimulatorTests.swift",
]

let package = Package(
    name: "MacTermPackage",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.3.0"),
    ],
    targets: [
        // Shared model + CLI library — named "MacTerm" so @testable import MacTerm works.
        // All types are internal; @testable import exposes them to tests.
        .target(
            name: "MacTerm",
            dependencies: [
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
            ],
            path: ".",
            exclude: modelExcludes.map { "MacTerm/Models/\($0)" } + [
                "MacTerm/Views",
                "MacTerm/MacTermApp.swift",
                "MacTerm/MacTerm.entitlements",
                "MacTerm/Assets.xcassets",
                "MacTermCLI/EntryPoint.swift",
                "MacTermTests",
                "MacTermCLITests",
                "scripts",
                "docs",
                "python",
                "HomebrewFormula",
                "project.yml",
                "CLAUDE.md",
                "README.md",
            ],
            sources: [
                "MacTerm/Models",
                "MacTermCLI",
            ]
        ),

        // CLI binary — just the @main entry point, depends on MacTerm library
        .executableTarget(
            name: "macterm-cli",
            dependencies: ["MacTerm"],
            path: "MacTermCLI",
            sources: ["EntryPoint.swift"]
        ),

        // Tests — @testable import MacTerm gives access to all internal types
        .testTarget(
            name: "MacTermTests",
            dependencies: ["MacTerm"],
            path: "MacTermTests",
            exclude: testExcludes
        ),
    ]
)
