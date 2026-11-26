# Releasing Binate

How a version goes from `main` to something a person can download and
install. The workflow that does the building is
[`.github/workflows/release.yml`](../.github/workflows/release.yml); this page
is the process around it. Tracking epic: gh #148.

## The short version

1. Merge everything that ships. Each PR that changes behaviour adds a line
   under `## [Unreleased]` in [`CHANGELOG.md`](../CHANGELOG.md).
2. On a branch, run the bump script, review the diff, open a PR titled
   `release: vX.Y.Z`, and merge it:
   ```bash
   cd binate-ui && npm run release:bump -- 0.2.0
   ```
3. Tag the merge commit on `main` and push the tag:
   ```bash
   git tag v0.2.0 && git push origin v0.2.0
   ```
4. The Release workflow builds every platform and creates a **draft** GitHub
   Release with all installers, standalone binaries and `SHA256SUMS`. Nothing
   is public yet.
5. Run the clean-machine checks below (gh #147) against the draft's assets.
6. Publish the draft from the Releases page. Publishing is the moment users
   can see it; everything before it can be redone.

If QA fails: delete the draft and the tag, fix on `main`, and start again from
step 2 with the next patch number. Don't move a tag that anyone may have
fetched.

## Versions

- **One version, one place.** `binate-ui/src-tauri/Cargo.toml` is the source
  of truth (gh #145). The app, `binate` and `binate-mcp` all report it;
  `tauri.conf.json` has no version of its own and derives it. `package.json`
  is kept in lockstep. `npm run check-version` enforces both in CI, and the
  Release workflow refuses a tag that doesn't match.
- **Semantic versioning.** Before 1.0, `0.x.0` may break things (settings
  format, CLI flags, socket protocol), `0.x.y` may not.
- **Pre-releases are `vX.Y.Z-N`**, digits only (`v0.2.0-1`). The Windows MSI
  format cannot carry letters in a pre-release, so `-rc.1` would fail the
  Windows job after the others had uploaded; the bump script and the workflow
  both refuse it. A tag with a `-` is published as a GitHub pre-release.
- `release:bump` edits `Cargo.toml`, `Cargo.lock`, `package.json`,
  `package-lock.json` and dates the changelog section. It never commits, tags
  or pushes, because a pushed tag starts a build.

## What a release contains

| Platform | App | Standalone |
|---|---|---|
| macOS | `Binate_<ver>_<arch>.dmg`, `Binate-macos-<arch>.app.tar.gz` | `binate-macos-<arch>`, `binate-mcp-macos-<arch>` |
| Windows | `Binate_<ver>_x64-setup.exe` (NSIS), `Binate_<ver>_x64_en-US.msi` | `binate-ui-windows-<arch>.exe` (portable), `binate-windows-<arch>.exe`, `binate-mcp-windows-<arch>.exe` |
| Linux | `.deb`, `.rpm` | `binate-ui-linux-<arch>`, `binate-linux-<arch>`, `binate-mcp-linux-<arch>` |

Plus `SHA256SUMS` over every asset. The checksum job fails, and the draft
stays incomplete, if any platform's installer or CLI/MCP binary is missing.
Architecture comes from the Rust host triple of the runner that built it;
universal macOS and arm64 Linux/Windows builds are gh #143.

The release notes are the version's `CHANGELOG.md` section followed by
GitHub's generated list of merged PRs (grouped by label, see
[`.github/release.yml`](../.github/release.yml)). A tag with no changelog
section fails before anything is built.

## Signing

**Releases ship unsigned for now** (decided November 2026: no Apple Developer
membership or Windows certificate yet). Unsigned is a supported state:

- the macOS `.app` is ad-hoc signed, so Gatekeeper offers *Open Anyway*
  rather than calling it "damaged";
- every release's notes include an **Installing** section, built from
  [InstallingARelease.md](InstallingARelease.md) by
  [`scripts/release/install-notes.sh`](../scripts/release/install-notes.sh),
  with the Open Anyway, quarantine and SmartScreen steps for each unsigned
  platform. CI checks the doc's sections on every PR;
- `SHA256SUMS` is the integrity check on every platform.

Signing is turned on by adding secrets, not by editing the workflow, and the
matching steps then drop out of the notes on their own. With none set, the
release builds unsigned, and each platform's job summary says so.

### macOS (gh #139)

| Secret | What it is |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the "Developer ID Application" certificate exported as `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | optional; found in the certificate when unset |
| `APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_P8` | App Store Connect API key for notarization (preferred) |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | or an Apple ID + app-specific password |

[`scripts/release/macos-signing.sh`](../scripts/release/macos-signing.sh)
imports the certificate into a throwaway keychain, lets `tauri build` sign,
notarize and staple the `.app`/`.dmg`, then signs and notarizes the `binate`
and `binate-mcp` binaries itself, before they are staged and hashed. The
keychain is deleted at the end of the job even when it fails.

**Unsigned, what users see:** the `.app` is ad-hoc signed, so macOS blocks the
first launch of a downloaded copy with "Apple could not verify…". The user
opens it once from System Settings → Privacy & Security → *Open Anyway*. For
the CLI, `xattr -d com.apple.quarantine binate`. Both are documented in
[InstallingARelease.md](InstallingARelease.md).

### Windows (gh #140)

| Setting | What it is |
|---|---|
| variable `WINDOWS_SIGN_COMMAND` | a command with `%1` for the file, e.g. `trusted-signing-cli -e <endpoint> -a <account> -c <profile> %1` or a `signtool sign … %1` line |
| secrets `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID` | credentials for Azure Artifact Signing, when that is the signer |

Tauri runs the command on the app and both installers (via a config overlay,
so `tauri.conf.json` carries nothing machine-specific); the workflow runs it
on `binate.exe` and `binate-mcp.exe` before staging.

**Unsigned, what users see:** SmartScreen shows "Windows protected your PC";
*More info* → *Run anyway*. An unsigned binary has no publisher, so this
warning doesn't fade with downloads the way a signed one's reputation does.

### Linux

Nothing to buy. Integrity is the `SHA256SUMS` file. A detached signature over
it (minisign or GPG) is part of gh #141.

## Where releases are published

Releases go to this repository by default. **While the repository is private,
its release downloads are private too**: only people with access to the repo
can fetch them. To ship to the public, either make the repository public, or
create a separate public repository for releases and set:

- variable `RELEASE_REPO` = `owner/name` of that repository
- secret `RELEASE_REPO_TOKEN` = a fine-grained token with *Contents: write* on it

The notes are still generated from this repository's PRs.

## Clean-machine QA (gh #147)

Before publishing, on a machine (or VM) that has never had Binate on it:

- [ ] macOS: open the `.dmg`, drag to Applications, launch. Signed: no
      warning. Unsigned: *Open Anyway* works, and nothing says "damaged".
- [ ] Windows: run the NSIS installer and the MSI; the app launches and
      appears in *Installed apps*; uninstall removes it.
- [ ] Linux: `sudo apt install ./binate-ui_*.deb` (and `dnf install` the rpm
      on a Fedora box); the app launches from the menu.
- [ ] Each platform: `binate --version` and `binate-mcp --version` print the
      tag's version; `binate ports` lists ports.
- [ ] Open a serial session against a device or a `socat` pair; send and
      receive.
- [ ] `sha256sum -c SHA256SUMS` passes on the downloaded files.
- [ ] The notes end with an **Installing** section listing the warning steps
      for exactly the platforms that are unsigned.

## Not done yet

- **Auto-update (gh #144).** Needs `tauri-plugin-updater` in the app, a signing
  key pair (free; the public key is compiled into the app), and a public URL
  for `latest.json` — so it waits on the publishing decision above.
- **Homebrew Cask and winget (gh #146).** Both need public download URLs. A
  Cask in a `homebrew-binate` tap can point at the `.dmg`; winget needs a
  manifest PR to `microsoft/winget-pkgs` per release. Both are much smoother
  with signed builds.
- **AppImage / Flatpak (gh #141)** and **universal / arm64 builds (gh #143)**.
