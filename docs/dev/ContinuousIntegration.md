# Continuous integration

[`build.yml`](../../.github/workflows/build.yml) runs on every pull request and on
every push to `main`. All of its jobs have to pass.

| Job | Machine | What it proves |
|---|---|---|
| Linux build and test | `ubuntu-24.04` | Lint, format, types, Rust and TypeScript tests, dependency audit, licences, installers, release scripts, and that every control can be clicked in a real browser at 800 to 1400 px |
| Linux E2E | `ubuntu-24.04` | The app builds, and works when driven through its window with simulated serial devices |
| Linux screenshots | `ubuntu-24.04`, in a container | Fixed screens look exactly like the committed images, pixel by pixel. See [Visual regression testing](VisualRegressionTesting.md) |
| macOS CLI and MCP | `macos-15` | The command line, the MCP server and the native menu. The app's window is not tested on macOS |
| Windows build and test | `windows-2025` | Lint, Rust and TypeScript tests, including the named-pipe code that exists only on Windows |
| Windows E2E | `windows-2025` | The app builds, opens, takes shortcuts, saves settings and answers the CLI and the MCP server |

## Not tested here

| What | Why | Where it is tested |
|---|---|---|
| Serial sessions in the Windows app: connecting, the script panel, batch runs | They need a COM port. The free virtual one, com0com, is a kernel driver with an old kind of signature that Windows Server 2025 is phasing out | By a maintainer. Yourself: [Windows](Windows.md#end-to-end-tests) |
| Real serial adapters and an RS485 bus | Hardware | By a maintainer: [Modbus on a real bus](ModbusHIL-TwoFTDI.md) |

A maintainer runs those on private machines, only on commits that are already on `main`.
If your change needs one of them, say so in the pull request.

## Rules for workflows

`node scripts/check-workflows.mjs`, part of the Linux job, checks the first five. It knows
the usual ways to write a workflow, not all of them, so a reviewer still reads every change
under `.github/`.

- **GitHub-hosted machines only**, by exact image name. A pull request can run any code
  on the machine a workflow names.
- **Actions are pinned to a full commit**, with the version in a comment. Dependabot
  proposes newer ones once a month
  ([`dependabot.yml`](../../.github/dependabot.yml)).
- **Read-only, no secrets, no `pull_request_target`.** The release workflow is the
  exception: it has the signing secrets, and its `draft` job can write.
- **No text from outside in a script**, such as a pull request's title or branch name.
- **The release workflow uses no cache.** Other runs could have written it.
- **A job installs what it needs at a fixed version**: Rust from `rust-toolchain.toml`,
  Node.js from `bothwire-ui/.node-version`, npm packages and the browser from
  `package-lock.json`, cargo tools with `scripts/ci-cargo-tool.sh <name> <version>`.

The WebDriver programs are the exception to fixed versions, because each has to match
the web engine on the machine. On Linux, `webkit2gtk-driver` comes from the same Ubuntu
package source as WebKitGTK. On Windows, `scripts/sync-msedgedriver.ps1` reads the
WebView2 version and downloads its driver on every run.

The screenshots job is stricter, because a different font or web engine moves pixels.
`bothwire-ui/e2e/visual/Dockerfile` installs both from a dated snapshot of the Ubuntu
archive. `npm run e2e:visual` runs the same container on your machine.

## Releases

[`release.yml`](../../.github/workflows/release.yml) starts only from a `v*` tag, or by
hand by someone with write access. By hand on a branch it is a rehearsal: it builds
everything and publishes nothing. It holds no token that could. Its files can be downloaded
from the run by anybody who is signed in to GitHub.
