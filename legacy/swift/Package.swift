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
    name: "BinatePackage",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.3.0"),
    ],
    targets: [
        // Shared model + CLI library — named "Binate" so @testable import Binate works.
        // All types are internal; @testable import exposes them to tests.
        .target(
            name: "Binate",
            dependencies: [
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
            ],
            path: ".",
            exclude: modelExcludes.map { "Binate/Models/\($0)" } + [
                "Binate/Views",
                "Binate/BinateApp.swift",
                "Binate/Binate.entitlements",
                "Binate/Assets.xcassets",
                "BinateCLI/EntryPoint.swift",
                "BinateTests",
                "BinateCLITests",
                "scripts",
                "docs",
                "python",
                "HomebrewFormula",
                "project.yml",
                "CLAUDE.md",
                "README.md",
            ],
            sources: [
                "Binate/Models",
                "BinateCLI",
            ]
        ),

        // CLI binary — just the @main entry point, depends on Binate library.
        // BINATE_CLI_SPM gates EntryPoint.swift's `import Binate`: it's needed
        // here (separate executable module) but not in the Xcode tool target,
        // where EntryPoint.swift compiles in the same module as the rest of the CLI.
        .executableTarget(
            name: "binate-cli",
            dependencies: ["Binate"],
            path: "BinateCLI",
            sources: ["EntryPoint.swift"],
            swiftSettings: [.define("BINATE_CLI_SPM")]
        ),

        // Tests — @testable import Binate gives access to all internal types
        .testTarget(
            name: "BinateTests",
            dependencies: ["Binate"],
            path: "BinateTests",
            exclude: testExcludes
        ),
    ]
)
