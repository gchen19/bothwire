# Releasing Bothwire

How a version goes from `main` to something a person can download and
install. The workflow that does the building is
[`.github/workflows/release.yml`](../../.github/workflows/release.yml); this page
is the process around it. Tracking epic: gh #148.

## The short version

1. Merge everything that ships. Each PR that changes behaviour adds a line
   under `## [Unreleased]` in [`CHANGELOG.md`](../../CHANGELOG.md).
2. On a branch, run the bump script, review the diff, open a PR titled
   `release: vX.Y.Z`, and merge it:
   ```bash
   cd bothwire-ui && npm run release:bump -- 0.2.0
   ```
3. Tag the merge commit on `main` and push the tag:
   ```bash
   git tag v0.2.0 && git push origin v0.2.0
   ```
4. The Release workflow builds every platform and creates a **draft** GitHub
   Release with all installers, standalone binaries and `SHA256SUMS`. Only
   people with write access see the draft, but
   [the run's files are not secret](#who-can-download-a-build-before-it-is-published).
5. Run the clean-machine checks below (gh #147) against the draft's assets.
6. Publish the draft from the Releases page. Only then is it on that page for
   everybody. Up to here everything can be redone, and after it nothing can.
7. Optional: [list the version in the MCP Registry](#mcp-registry).

To try the pipeline without releasing anything, run the workflow by hand on a
branch (Actions → Release → *Run workflow*, or
`gh workflow run release.yml --ref <branch>`). It builds and checks every
platform and keeps the files for a week as a workflow artifact named `rehearsal`.

If a tag's build fails for a reason outside the code, run the workflow again
**on the tag**: it builds that tag and replaces the draft's files. A release
that is already published is refused, not changed.

If QA fails:

1. Delete the draft on the Releases page.
2. Delete the run's artifacts, [as shown below](#who-can-download-a-build-before-it-is-published).
3. Delete the tag: `git push origin :refs/tags/v0.2.0 && git tag -d v0.2.0`. The
   tag rules allow that to the repository's admin only.
4. Fix on `main`, with a line under `## [Unreleased]`, and start again from step 2
   with the next patch number. Never use the old number again: somebody may have
   fetched the tag. In the same pull request, move the failed version's changelog
   lines into the new section, because nobody ever got that version.

## Who can download a build before it is published

In a public repository, anybody who is signed in to GitHub can open the Release run
and download its artifacts. That goes for a release's files before QA, for files that
failed QA, and for a rehearsal's. The draft itself, and its files, are visible only to
people with write access.

So the workflow keeps the artifacts of a tag's build for one day. QA does not need
them, however long it takes: it uses the draft's files, which stay until you delete the
draft. The day is for *Re-run failed jobs*, whose later jobs read what the earlier ones
uploaded. After more than a day, use *Re-run all jobs* instead. The same goes if the
`release` environment has a required reviewer who takes longer than that.

To delete the artifacts of a run at once, press the bin beside each one on the run's
page, or:

```bash
GH_REPO=gchen19/bothwire
gh run list -R $GH_REPO --workflow release.yml          # the run's ID
gh api "repos/$GH_REPO/actions/runs/<run-id>/artifacts" --jq '.artifacts[].id' |
  while read -r id; do gh api -X DELETE "repos/$GH_REPO/actions/artifacts/$id"; done
```

## Versions

- **One version, one place.** `bothwire-ui/src-tauri/Cargo.toml` is the source
  of truth (gh #145). The app, `bothwire` and `bothwire-mcp` all report it;
  `tauri.conf.json` has no version of its own and derives it. `package.json`
  is kept in lockstep. `npm run check-version` enforces both in CI, and the
  Release workflow refuses a tag that doesn't match.
- **Semantic versioning.** Before 1.0, `0.x.0` may break things (settings
  format, CLI flags, socket protocol), `0.x.y` may not.
- **Pre-releases are `vX.Y.Z-N`**, digits only (`v0.2.0-1`). The Windows MSI
  format cannot carry letters in a pre-release, so the bump script and the
  workflow both refuse `-rc.1`. A tag with a `-` is published as a GitHub pre-release.
- **The full release after a pre-release takes the next patch number**: `v0.1.1`
  after `v0.1.0-1`, never `v0.1.0`. To Debian and Ubuntu `0.1.0-1` is newer than
  `0.1.0`, so the `.deb` would not upgrade.
- `release:bump` edits `Cargo.toml`, `Cargo.lock`, `package.json`,
  `package-lock.json` and dates the changelog section. It never commits, tags
  or pushes, because a pushed tag starts a build.

## What a release contains

| Platform | App | Standalone |
|---|---|---|
| macOS | `Bothwire_<ver>_universal.dmg`, `Bothwire-macos-universal.app.tar.gz` | `bothwire-macos-universal`, `bothwire-mcp-macos-universal` |
| Windows | `Bothwire_<ver>_x64-setup.exe` (NSIS), `Bothwire_<ver>_x64_en-US.msi` | `bothwire-ui-windows-<arch>.exe` (portable), `bothwire-windows-<arch>.exe`, `bothwire-mcp-windows-<arch>.exe` |
| Linux | `.deb`, `.rpm` | `bothwire-ui-linux-<arch>`, `bothwire-linux-<arch>`, `bothwire-mcp-linux-<arch>` |

Plus `bothwire-mcp.mcpb`, the MCP server and the CLI for all three systems in one
[MCP bundle](https://github.com/modelcontextprotocol/mcpb), and `server.json`, its entry
for the [MCP Registry](#mcp-registry). Both are made by
[`scripts/release/build-mcpb.py`](../../scripts/release/build-mcpb.py) from the standalone
binaries and the templates in `scripts/release/mcpb/`. A bundle can choose a program by
system but not by processor, so arm64 builds (gh #143) will need a bundle of their own.

Plus `LICENSE`, `NOTICE`, `THIRD-PARTY-NOTICES.txt`, and `SHA256SUMS` over
every asset. If anything on this list is missing, the last job fails and no
draft is created. macOS is one universal build for Apple Silicon and Intel;
`<arch>` is `x86_64` elsewhere. arm64 Linux and Windows builds are gh #143.

**Linux floor.** Builds run on Ubuntu 22.04 so that they start on anything with
glibc 2.35 or later. The number lives in
[`tauri.linux.conf.json`](../../bothwire-ui/src-tauri/tauri.linux.conf.json) as the
package's `libc6` dependency; `scripts/release/check-glibc.sh` fails the build if
a binary needs more, and the job then installs the `.deb` on Debian 12.

The release notes are the version's `CHANGELOG.md` section, the install steps, and
GitHub's list of the PRs merged since the last release (grouped by label, see
[`.github/release.yml`](../../.github/release.yml)). The first release has no such
list, because it would hold every PR since the project began. A tag with no
changelog section fails before anything is built.

## Licences

Bothwire is Apache-2.0. `THIRD-PARTY-NOTICES.txt` lists every shipped Rust crate
and npm package with its licence text; it is inside every installer and
attached to each release. After any dependency change run `npm run notices` in
`bothwire-ui/` and commit the result: CI fails if the file is stale, or if a
dependency's licence is not on the allow list in
[`third-party-notices.mjs`](../../bothwire-ui/scripts/third-party-notices.mjs).

## Signing

**Releases ship unsigned for now**: the project has no Apple Developer membership
and no Windows certificate. Unsigned is a supported state:

- the macOS `.app` is ad-hoc signed, so Gatekeeper offers *Open Anyway*
  rather than calling it "damaged";
- every release's notes include an **Installing** section, built from
  [InstallingARelease.md](../InstallingARelease.md) by
  [`scripts/release/install-notes.sh`](../../scripts/release/install-notes.sh),
  with the Open Anyway, quarantine and SmartScreen steps for each unsigned
  platform. CI checks the doc's sections on every PR;
- `SHA256SUMS` is the integrity check on every platform.

Signing is turned on by adding secrets to the `release` environment, not by
editing the workflow, and the matching steps then drop out of the notes on
their own. With none set, the release builds unsigned, and each platform's job
summary says so.

### macOS (gh #139)

| Secret | What it is |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the "Developer ID Application" certificate exported as `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | optional; found in the certificate when unset |
| `APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_P8` | App Store Connect API key for notarization (preferred) |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | or an Apple ID + app-specific password |

[`scripts/release/macos-signing.sh`](../../scripts/release/macos-signing.sh)
imports the certificate into a throwaway keychain, lets `tauri build` sign,
notarize and staple the `.app`/`.dmg`, then signs and notarizes the `bothwire`
and `bothwire-mcp` binaries itself, before they are staged and hashed. If
notarization was announced and any part of it does not happen, the job fails. The
keychain is deleted at the end of the job even when it fails.

**Unsigned, what users see:** the `.app` is ad-hoc signed, so macOS blocks the
first launch of a downloaded copy with "Apple could not verify…". The user
opens it once from System Settings → Privacy & Security → *Open Anyway*. For
the CLI, `xattr -d com.apple.quarantine bothwire`. Both are documented in
[InstallingARelease.md](../InstallingARelease.md).

### Windows (gh #140)

| Setting | What it is |
|---|---|
| variable `WINDOWS_SIGN_COMMAND` | a command with `%1` for the file, e.g. `trusted-signing-cli -e <endpoint> -a <account> -c <profile> %1` or a `signtool sign … %1` line. Quote paths and arguments with spaces as you would in `cmd.exe` |
| secrets `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID` | credentials for Azure Artifact Signing, when that is the signer |

[`scripts/release/windows-sign.ps1`](../../scripts/release/windows-sign.ps1) runs
the command. Tauri calls it for every `.exe` it packs and for both installers
(via a config overlay, so `tauri.conf.json` carries nothing machine-specific);
the workflow calls it for the standalone copies, then checks that every file it
is about to upload has a valid signature.

**Unsigned, what users see:** SmartScreen shows "Windows protected your PC";
*More info* → *Run anyway*. An unsigned binary has no publisher, so this
warning doesn't fade with downloads the way a signed one's reputation does.

### Linux

Nothing to buy. Integrity is the `SHA256SUMS` file. A detached signature over
it (minisign or GPG) is part of gh #141.

## Runners, permissions and settings

Every release job runs on a GitHub-hosted runner, built with the Rust version in
[`rust-toolchain.toml`](../../rust-toolchain.toml), `npm ci` and `cargo --locked`.
Every job has read access only, except the last one, which creates the draft and
runs only on a tag.

Set up once in the repository's settings. Some of these can only be set while the
repository is public. Read each one back afterwards.

- **Private vulnerability reporting: on.** `SECURITY.md`, the code of conduct and the
  issue forms send people there, and name no other private contact.
- **Actions → General:**
  - Allow only selected actions: those created by GitHub, and `Swatinem/rust-cache@*`.
    Require actions to be pinned to a full-length commit.
  - Require approval for fork pull requests from **all external contributors**. Before
    approving, read what the pull request changes under `.github/`, and do not approve
    one while a release is building.
  - Workflow permissions: read only.
- **Environment `release`:** choose *Selected branches and tags* and add `v*` with the
  type **Tag**. The same pattern as a branch rule matches no tag, and the macOS, Windows
  and draft jobs would be refused. It holds the signing secrets above. Required reviewers
  are optional.
- **Environment `release-rehearsal`:** no secrets, no variables and no rules. Runs on a
  branch use it.
- **Two tag rulesets for `v*`:**
  - *Restrict updates*, with an empty bypass list: nobody moves a tag. Untick *Restrict
    deletions* here, which GitHub ticks by default, or a failed release cannot be removed.
  - *Restrict creations* and *Restrict deletions*, with the repository admin on the
    bypass list: only the admin starts a release or removes a failed one.
- **A branch ruleset for `main`:** require a pull request, block force pushes, restrict
  deletions. Leave the status checks out until
  [`build.yml`](../../.github/workflows/build.yml) has passed once on `main`; before that
  they would block the fixes it needs. Start it by hand (*Run workflow*) if no push did.
  Then require these six, with GitHub Actions as their source: `Linux build and test`,
  `Linux E2E`, `Linux screenshots`, `macOS CLI and MCP`, `Windows build and test` and
  `Windows E2E`.
- **Release immutability: on**, so that a published release's files and tag cannot be
  changed.

## Where releases are published

Releases go to this repository. A fork that wants them somewhere else sets the
variable `RELEASE_REPO` to `owner/name` and the secret `RELEASE_REPO_TOKEN` to a
fine-grained token with *Contents: write* on that repository.

## Clean-machine QA (gh #147)

Before publishing, on a machine (or VM) that has never had Bothwire on it. Download the
files from the draft with a browser, as users do: macOS and Windows do not warn about a
file that `gh` or `curl` fetched.

- [ ] macOS: open the `.dmg`, drag to Applications, launch. Signed: no
      warning. Unsigned: *Open Anyway* works, and nothing says "damaged".
- [ ] Windows: run the NSIS installer and the MSI; the app launches and
      appears in *Installed apps*; uninstall removes it.
- [ ] Linux: `sudo apt install ./Bothwire_*_amd64.deb` (and `dnf install` the rpm
      on a Fedora box); the app launches from the menu. Include the oldest
      supported system, Ubuntu 22.04 or Debian 12.
- [ ] Each platform: `bothwire --version` and `bothwire-mcp --version` print the
      tag's version; `bothwire ports` lists ports.
- [ ] Open a serial session against a device or a `socat` pair; send and
      receive.
- [ ] macOS and Windows: `bothwire-mcp.mcpb`, downloaded with a browser, installs in
      Claude Desktop, and the agent can list the ports. The programs in it are the
      standalone ones, so while they are unsigned the system may refuse to start them.
- [ ] `sha256sum -c SHA256SUMS` passes on the downloaded files.
- [ ] The notes have an **Installing** section with the warning steps for exactly
      the platforms that are unsigned. In the first release nothing follows it.

## MCP Registry

The [MCP Registry](https://modelcontextprotocol.io/registry/about) lists servers for MCP
clients. It keeps only the entry, and clients download the bundle from the release. The
workflow never publishes there. A person does, **after** the release is public, because
the registry checks that the bundle can be downloaded:

```bash
brew install mcp-publisher
cd "$(mktemp -d)"
GH_TOKEN=$(gh auth token -u gchen19) gh release download v0.2.0 -R gchen19/bothwire -p server.json
mcp-publisher login github     # as gchen19, who owns the name io.github.gchen19/bothwire
mcp-publisher publish
```

Use the release's own `server.json`: it has the SHA-256 of exactly that bundle, and
clients refuse a file that does not match. A published version cannot be changed, so a
mistake needs a new release. The registry is still a preview and may lose its data.

## Not done yet

- **Auto-update (gh #144).** Needs `tauri-plugin-updater` in the app, a signing
  key pair (free; the public key is compiled into the app), and a public URL
  for `latest.json`.
- **Homebrew Cask and winget (gh #146).** Both need public download URLs. A
  Cask in a `homebrew-bothwire` tap can point at the `.dmg`; winget needs a
  manifest PR to `microsoft/winget-pkgs` per release. Both are much smoother
  with signed builds.
- **AppImage / Flatpak (gh #141)** and **arm64 Linux / Windows builds (gh #143)**.
