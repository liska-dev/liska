#!/usr/bin/env python3
"""Fail when a release binary is over its size limit (SPEC 2.1 and 2.2).

usage: check_binary_size.py <liska binary> <liska-tools binary>
"""

import sys
from pathlib import Path

MB = 1_000_000
LIMITS = {
    "liska": 35.4 * MB,
    "liska.exe": 30.4 * MB,
    "liska-tools": 45 * MB,
    "liska-tools.exe": 45 * MB,
}


def check(name: str, size: int) -> bool:
    return size <= LIMITS[name]


def main(paths: list[str]) -> int:
    if not paths:
        print(__doc__, file=sys.stderr)
        return 2
    ok = True
    for path in map(Path, paths):
        size = path.stat().st_size
        good = check(path.name, size)
        ok &= good
        print(
            f"{'ok' if good else 'TOO LARGE'}: {path.name} "
            f"{size / MB:.1f} MB (limit {LIMITS[path.name] / MB:.1f} MB)"
        )
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
