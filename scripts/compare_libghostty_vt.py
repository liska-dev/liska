#!/usr/bin/env python3
"""Check that vendor/libghostty-vt is official Ghostty plus our documented patches.

Fetches the recorded commit from the official repository, applies every patch in
vendor/patches/libghostty-vt, and compares the result with the vendored tree byte
for byte. Nothing from either tree is executed. Run it whenever the vendored
engine or its patches change.

Exit status: 0 when every file is accounted for, 1 when one is not.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

UPSTREAM = "https://github.com/ghostty-org/ghostty.git"
ROOT = Path(__file__).resolve().parent.parent
PREFIX = "vendor/libghostty-vt/"
# Written by upstream's dist step, so it has no upstream counterpart.
GENERATED = {"VERSION"}
# Zig's build output and package downloads (Zig checks the latter by hash).
BUILD_DIRS = {".zig-cache", "zig-out", "zig-pkg"}
MAX_LISTED = 50


def git(*args: str, cwd: Path) -> str:
    return subprocess.run(
        ["git", *args], cwd=cwd, check=True, capture_output=True, text=True
    ).stdout


def vendored_files(root: Path) -> list[str]:
    """Every file on disk, so an untracked extra cannot hide from the check."""
    base = root / PREFIX
    return sorted(
        path.relative_to(base).as_posix()
        for path in base.rglob("*")
        if (path.is_file() or path.is_symlink())
        and path.relative_to(base).parts[0] not in BUILD_DIRS
    )


def compare(vendored: Path, pristine: Path, files: list[str], version: str) -> list[str]:
    """Return one line per file the patched upstream tree does not explain."""
    problems = []
    for name in files:
        ours, theirs = vendored / name, pristine / name
        if name in GENERATED:
            if ours.read_text().strip() != version:
                problems.append(f"unexpected content: {name}")
        elif not theirs.is_file():
            problems.append(f"not in upstream: {name}")
        elif ours.read_bytes() != theirs.read_bytes():
            problems.append(f"differs from upstream plus patches: {name}")
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--upstream", default=UPSTREAM, help="repository to fetch from")
    args = parser.parse_args()

    meta = json.loads((ROOT / "vendor/libghostty-vt.vendor.json").read_text())
    commit = meta["source_commit"]
    version = meta["extracted_dir"].removeprefix("libghostty-vt-")
    patches = sorted((ROOT / "vendor/patches/libghostty-vt").glob("*.patch"))

    with tempfile.TemporaryDirectory(prefix="ghostty-compare-") as tmp:
        upstream = Path(tmp)
        git("init", "-q", cwd=upstream)
        git("fetch", "-q", "--depth", "1", args.upstream, commit, cwd=upstream)
        git("checkout", "-q", "FETCH_HEAD", cwd=upstream)
        if git("rev-parse", "HEAD", cwd=upstream).strip() != commit:
            print(f"error: upstream did not return {commit}", file=sys.stderr)
            return 1
        for patch in patches:
            # -p3 strips a/vendor/libghostty-vt/.
            git("apply", "-p3", str(patch), cwd=upstream)
        files = vendored_files(ROOT)
        problems = compare(ROOT / PREFIX, upstream, files, version)

    for problem in problems[:MAX_LISTED]:
        print(problem)
    if len(problems) > MAX_LISTED:
        print(f"... and {len(problems) - MAX_LISTED} more")
    verdict = "FAILED" if problems else "ok"
    print(
        f"{verdict}: {len(files)} vendored files, {len(patches)} patches, "
        f"{len(problems)} unexplained, upstream {commit[:12]}"
    )
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
