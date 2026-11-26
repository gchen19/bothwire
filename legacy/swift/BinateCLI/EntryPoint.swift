// CLI entry point.
//
// Under SwiftPM this file is the only source in the `binate-cli` executable
// target, so it imports the sibling `Binate` library to reach `BinateCLI`.
// In the Xcode `BinateCLI` tool target there is no separate module — this file
// is compiled alongside the rest of BinateCLI/ and Binate/Models, so `BinateCLI`
// is already in scope and importing a `Binate` module would be unresolvable.
// The import is therefore gated on the SwiftPM-only `BINATE_CLI_SPM` define
// (set on the executable target in Package.swift).
#if BINATE_CLI_SPM
import Binate
#endif

@main
enum CLI {
    static func main() {
        BinateCLI.main()
    }
}
