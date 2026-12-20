"""Check the main-only producer can save exact locked tool archives, not installed programs."""

import hashlib
import pathlib
import sys
import tomllib


def wanted(lock_path: str, tool: str) -> str:
    with open(lock_path, "rb") as lock:
        entries = tomllib.load(lock)["tools"][tool]
    if len(entries) != 1:
        raise ValueError(f"{tool}: expected exactly one locked tool version")
    platform = entries[0]["platforms.linux-x64"]
    source = platform.get("checksum_source")
    algo, sep, digest = platform["checksum"].partition(":")
    if source or sep != ":" or algo != "sha256" or len(digest) != 64:
        raise ValueError(f"{tool}: need an independently pinned Linux x64 SHA-256")
    return digest


def main() -> None:
    if len(sys.argv) != 3 or sys.argv[2] not in {"node", "node-sccache"}:
        raise ValueError("usage: check-mise-download-archives.py <downloads-cas> <node|node-sccache>")
    root = pathlib.Path(sys.argv[1]).resolve(strict=True)
    missing = {"node": wanted("mise.lock", "node")}
    if sys.argv[2] == "node-sccache":
        missing["sccache"] = wanted("mise.ci.lock", "sccache")

    for archive in root.glob("blobs/*/artifact"):
        if archive.is_symlink() or not archive.is_file() or not archive.resolve().is_relative_to(root):
            continue
        with archive.open("rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
        for tool, pin in tuple(missing.items()):
            if digest == pin:
                print(f"{tool}: verified pinned archive in the main-only Mise cache")
                del missing[tool]
        if not missing:
            return
    raise SystemExit("No matching pinned archive for: " + ", ".join(missing))


if __name__ == "__main__":
    main()
