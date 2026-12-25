#!/usr/bin/env python3
"""Pack the MCP server as one bundle for every platform, and describe it for the
MCP Registry.

  build-mcpb.py <dist> --version <x.y.z> --repo <owner/name>

Reads the standalone binaries that the build jobs left in <dist> and adds:

  bothwire-mcp.mcpb   a zip that MCP clients such as Claude Desktop install
  server.json         the MCP Registry's entry for exactly that file. A person
                      publishes it once the release is public, see
                      docs/dev/RELEASING.md

Both are filled in from scripts/release/mcpb/. The bundle holds `bothwire` beside
`bothwire-mcp`, because the server opens a port by running it. A manifest can name
a program for each system but not for each processor, so there is one of each.

The modes are written here and not taken from the files: a workflow artifact does
not keep them, and without them the client cannot start the server. The times are
fixed, so the same files always give the same bundle.
"""

import argparse
import hashlib
import json
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TEMPLATES = ROOT / "scripts/release/mcpb"
BUNDLE = "bothwire-mcp.mcpb"

# Path in the bundle: asset in <dist>. The folders are the manifest's platform names.
PROGRAMS = {
    "server/darwin/bothwire": "bothwire-macos-universal",
    "server/darwin/bothwire-mcp": "bothwire-mcp-macos-universal",
    "server/linux/bothwire": "bothwire-linux-x86_64",
    "server/linux/bothwire-mcp": "bothwire-mcp-linux-x86_64",
    "server/win32/bothwire.exe": "bothwire-windows-x86_64.exe",
    "server/win32/bothwire-mcp.exe": "bothwire-mcp-windows-x86_64.exe",
}
DOCUMENTS = {
    "icon.png": ROOT / "bothwire-ui/src-tauri/icons/icon.png",
    "LICENSE": ROOT / "LICENSE",
    "NOTICE": ROOT / "NOTICE",
    "THIRD-PARTY-NOTICES.txt": ROOT / "THIRD-PARTY-NOTICES.txt",
}


def fill(template: str, values: dict) -> bytes:
    text = (TEMPLATES / template).read_text(encoding="utf-8")
    for name, value in values.items():
        text = text.replace(f"@{name}@", value)
    json.loads(text)
    return text.encode("utf-8")


def add(bundle: zipfile.ZipFile, name: str, data: bytes, mode: int) -> None:
    info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3  # Unix, or the mode below is ignored
    info.external_attr = (0o100000 | mode) << 16
    bundle.writestr(info, data)


def main() -> int:
    parser = argparse.ArgumentParser(description="Pack the MCP server for release")
    parser.add_argument("dist", type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--repo", required=True, help="where the release is published, owner/name")
    args = parser.parse_args()

    missing = [asset for asset in PROGRAMS.values() if not (args.dist / asset).is_file()]
    for asset in missing:
        print(f"::error::the bundle needs {asset}, which is not in {args.dist}", file=sys.stderr)
    if missing:
        return 1

    path = args.dist / BUNDLE
    with zipfile.ZipFile(path, "w") as bundle:
        add(bundle, "manifest.json", fill("manifest.json", {"VERSION": args.version}), 0o644)
        for name, source in DOCUMENTS.items():
            add(bundle, name, source.read_bytes(), 0o644)
        for name, asset in PROGRAMS.items():
            add(bundle, name, (args.dist / asset).read_bytes(), 0o755)

    sha256 = hashlib.sha256(path.read_bytes()).hexdigest()
    values = {"VERSION": args.version, "REPO": args.repo, "SHA256": sha256}
    (args.dist / "server.json").write_bytes(fill("server.json", values))
    print(f"{path}: {path.stat().st_size} bytes, sha256 {sha256}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
