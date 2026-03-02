class MactermCli < Formula
  desc "Command-line interface for MacTerm serial terminal"
  homepage "https://github.com/georgechen/MacTerm"
  license "MIT"
  head "https://github.com/georgechen/MacTerm.git", branch: "main"

  depends_on xcode: ["16.0", :build]
  depends_on "xcodegen" => :build
  depends_on :macos

  def install
    system "xcodegen", "generate"
    system "xcodebuild",
           "-project", "MacTerm.xcodeproj",
           "-scheme", "MacTermCLI",
           "-configuration", "Release",
           "-destination", "platform=macOS",
           "-derivedDataPath", buildpath/"DerivedData",
           "build"

    bin.install buildpath/"DerivedData/Build/Products/Release/macterm"
    man1.install "docs/macterm.1"

    generate_completions_from_executable(bin/"macterm", "--generate-completion-script")
  end

  test do
    assert_match "MacTerm CLI", shell_output("#{bin}/macterm --help")
    assert_match version.to_s, shell_output("#{bin}/macterm --version")
  end
end
