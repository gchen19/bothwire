class Binate < Formula
  desc "Command-line interface for Binate serial terminal"
  homepage "https://github.com/gchen19/binate"
  license "Apache-2.0"
  head "https://github.com/gchen19/binate.git", branch: "main"

  depends_on xcode: ["16.0", :build]
  depends_on "xcodegen" => :build
  depends_on :macos

  def install
    system "xcodegen", "generate"
    system "xcodebuild",
           "-project", "Binate.xcodeproj",
           "-scheme", "BinateCLI",
           "-configuration", "Release",
           "-destination", "platform=macOS",
           "-derivedDataPath", buildpath/"DerivedData",
           "build"

    bin.install buildpath/"DerivedData/Build/Products/Release/binate"
    man1.install "docs/binate.1"

    generate_completions_from_executable(bin/"binate", "--generate-completion-script")
  end

  test do
    assert_match "Binate CLI", shell_output("#{bin}/binate --help")
    assert_match version.to_s, shell_output("#{bin}/binate --version")
  end
end
