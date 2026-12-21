#!/usr/bin/env python3
"""What the release workflow needs besides compiling (.github/workflows/release.yml).

  release.py tag v0.1.0-rc.1           version, channel and build id for GitHub's output
  release.py notes 0.1.0               that version's section of CHANGELOG.md
  release.py pack NAME LISKA TOOLS DIR liska-NAME.tar.gz with both programs and the licence
  release.py deb ARCH VERSION LISKA TOOLS DIR    a .deb, built with dpkg-deb
  release.py rpm ARCH VERSION LISKA TOOLS DIR    an .rpm, built with rpmbuild
  release.py sums DIR                  SHA256SUMS of every file in DIR
  release.py formula VERSION SUMS OUT  the Homebrew formula for liska-dev/homebrew-tap

Only the standard library: it runs on every runner without installing anything.
"""
import argparse
import hashlib
import io
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPOSITORY = "https://github.com/liska-dev/liska"
HOMEPAGE = "https://liska-dev.github.io"
SUMMARY = "Light terminal multiplexer for shells, coding agents and files"
DESCRIPTION = (
    "Liska keeps shells, coding agents and its own tools (file manager, git, editor,\n"
    "markdown viewer) side by side in one terminal. Close the terminal and everything\n"
    "keeps running."
)
MAINTAINER = "rlegnain <11955043+rlegnain@users.noreply.github.com>"
TAG = re.compile(r"^v(\d+\.\d+\.\d+)(?:-(rc)\.(\d+))?$")
# Every archive, in the order of the Homebrew formula: (system, processor) -> file.
ARCHIVES = {
    ("macos", "arm"): "liska-macos-arm64.tar.gz",
    ("macos", "intel"): "liska-macos-x64.tar.gz",
    ("linux", "arm"): "liska-linux-arm64.tar.gz",
    ("linux", "intel"): "liska-linux-x64.tar.gz",
}


def cargo_version(manifest: Path) -> str:
    """The version under [package] or [workspace.package] (no tomllib: Python 3.10 has none)."""
    text = manifest.read_text(encoding="utf-8")
    section = re.search(r"^\[(?:workspace\.)?package\]\n(.*?)(?=^\[|\Z)", text, re.M | re.S)
    found = section and re.search(r'^version\s*=\s*"([^"]+)"', section.group(1), re.M)
    if not found:
        raise ValueError(f"no version in {manifest}")
    return found.group(1)


def parse_tag(tag: str) -> dict:
    """v0.1.0 is a release; v0.1.0-rc.1 a pre-release. Both name a version of both workspaces."""
    match = TAG.match(tag)
    if not match:
        raise ValueError(f"{tag!r} is not a release tag like v0.1.0 or v0.1.0-rc.1")
    version, channel, build_id = match.groups()
    for manifest in (ROOT / "Cargo.toml", ROOT / "tools" / "Cargo.toml"):
        found = cargo_version(manifest)
        if found != version:
            raise ValueError(f"{tag} does not match version {found} in {manifest.relative_to(ROOT)}")
    return {
        "version": version,
        "full": version + (f"-{channel}.{build_id}" if channel else ""),
        "channel": channel or "stable",
        "build_id": build_id or "",
        "prerelease": "true" if channel else "false",
    }


def notes(version: str, changelog: Path = ROOT / "CHANGELOG.md") -> str:
    """The text under `## <version>`, up to the next version."""
    text = changelog.read_text(encoding="utf-8")
    match = re.search(rf"^## {re.escape(version)}\b[^\n]*\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not match or not match.group(1).strip():
        raise ValueError(f"CHANGELOG.md has no section for {version}")
    return match.group(1).strip() + "\n"


def _add(archive: tarfile.TarFile, name: str, data: bytes, mode: int) -> None:
    info = tarfile.TarInfo(name)
    info.size, info.mode, info.mtime = len(data), mode, 0
    info.uname = info.gname = "root"
    archive.addfile(info, io.BytesIO(data))


def pack(name: str, liska: Path, tools: Path, out_dir: Path) -> Path:
    """Both programs side by side, as Liska expects them, with the licence and notice."""
    out = out_dir / f"liska-{name}.tar.gz"
    with tarfile.open(out, "w:gz", format=tarfile.PAX_FORMAT) as archive:
        _add(archive, "liska", liska.read_bytes(), 0o755)
        _add(archive, "liska-tools", tools.read_bytes(), 0o755)
        for extra in ("LICENSE", "NOTICE", "README.md"):
            _add(archive, extra, (ROOT / extra).read_bytes(), 0o644)
    return out


def package_version(full: str) -> str:
    """0.1.0-rc.1 becomes 0.1.0~rc.1: both dpkg and rpm sort it before 0.1.0."""
    return full.replace("-", "~")


def asset_name(name: str) -> str:
    """The name GitHub gives a release file: it turns `~` into `.`. Named so from
    the start, the file is found under the name that SHA256SUMS lists."""
    return name.replace("~", ".")


def _tree(root: Path, liska: Path, tools: Path) -> None:
    for source, target in ((liska, "usr/bin/liska"), (tools, "usr/bin/liska-tools")):
        path = root / target
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, path)
        path.chmod(0o755)
    docs = root / "usr/share/doc/liska"
    docs.mkdir(parents=True, exist_ok=True)
    for extra in ("LICENSE", "NOTICE"):
        shutil.copyfile(ROOT / extra, docs / extra)
        (docs / extra).chmod(0o644)


def deb(arch: str, full: str, liska: Path, tools: Path, out_dir: Path) -> Path:
    version = package_version(full)
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary) / "liska"
        _tree(root, liska, tools)
        size = sum(p.stat().st_size for p in root.rglob("*") if p.is_file()) // 1024 + 1
        control = root / "DEBIAN" / "control"
        control.parent.mkdir()
        description = "\n".join(f" {line}" for line in DESCRIPTION.splitlines())
        control.write_text(
            f"Package: liska\nVersion: {version}\nArchitecture: {arch}\nMaintainer: {MAINTAINER}\n"
            f"Installed-Size: {size}\nRecommends: git\nSection: utils\nPriority: optional\n"
            f"Homepage: {HOMEPAGE}\nDescription: {SUMMARY}\n{description}\n",
            encoding="utf-8",
        )
        out = out_dir / asset_name(f"liska_{version}_{arch}.deb")
        subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(root), str(out)], check=True, capture_output=True)
    return out


def rpm(arch: str, full: str, liska: Path, tools: Path, out_dir: Path) -> Path:
    version = package_version(full)
    with tempfile.TemporaryDirectory() as temporary:
        top = Path(temporary)
        root = top / "root"
        _tree(root, liska, tools)
        spec = top / "liska.spec"
        spec.write_text(
            f"Name: liska\nVersion: {version}\nRelease: 1\nSummary: {SUMMARY}\nLicense: Apache-2.0\n"
            f"URL: {HOMEPAGE}\nRecommends: git\nAutoReqProv: no\n\n%description\n{DESCRIPTION}\n\n"
            "%install\ncp -a %{_sourcedir}/root/. %{buildroot}/\n\n"
            "%files\n%attr(0755,root,root) /usr/bin/liska\n%attr(0755,root,root) /usr/bin/liska-tools\n"
            "%license /usr/share/doc/liska/LICENSE\n%doc /usr/share/doc/liska/NOTICE\n",
            encoding="utf-8",
        )
        subprocess.run(
            ["rpmbuild", "-bb", "--target", arch, "--define", f"_topdir {top}", "--define", f"_sourcedir {top}",
             # The programs are already stripped and static; leave them as they are.
             "--define", "__strip /bin/true", "--define", "debug_package %{nil}", str(spec)],
            check=True, capture_output=True,
        )
        built = next((top / "RPMS").rglob("*.rpm"))
        out = out_dir / asset_name(built.name)
        shutil.copyfile(built, out)
    return out


def sums(directory: Path) -> Path:
    lines = []
    for path in sorted(p for p in directory.iterdir() if p.is_file() and p.name != "SHA256SUMS"):
        lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")
    out = directory / "SHA256SUMS"
    out.write_text("".join(lines), encoding="utf-8")
    return out


def formula(version: str, sums_file: Path) -> str:
    """Homebrew downloads the release's archives; nothing is compiled on the user's machine."""
    known = {}
    for line in sums_file.read_text(encoding="utf-8").splitlines():
        digest, name = line.split(maxsplit=1)
        known[name.lstrip("*")] = digest
    blocks = []
    for system in ("macos", "linux"):
        inner = []
        for cpu in ("arm", "intel"):
            name = ARCHIVES[(system, cpu)]
            if name not in known:
                raise ValueError(f"SHA256SUMS has no {name}")
            inner.append(
                f"    on_{cpu} do\n"
                f'      url "{REPOSITORY}/releases/download/v{version}/{name}"\n'
                f'      sha256 "{known[name]}"\n'
                "    end\n"
            )
        blocks.append(f"  on_{system} do\n{''.join(inner)}  end\n")
    return (
        "# Written by scripts/release.py in liska-dev/liska for every release. Edits here are replaced.\n"
        "class Liska < Formula\n"
        f'  desc "{SUMMARY}"\n'
        f'  homepage "{HOMEPAGE}"\n'
        f'  version "{version}"\n'
        '  license "Apache-2.0"\n\n'
        + "\n".join(blocks)
        + "\n  def install\n"
        '    bin.install "liska", "liska-tools"\n'
        "  end\n\n"
        "  test do\n"
        '    assert_match version.to_s, shell_output("#{bin}/liska --version")\n'
        "  end\n"
        "end\n"
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("tag").add_argument("tag")
    sub.add_parser("notes").add_argument("version")
    p = sub.add_parser("pack")
    for name in ("name", "liska", "tools", "out"):
        p.add_argument(name)
    for kind in ("deb", "rpm"):
        p = sub.add_parser(kind)
        for name in ("arch", "version", "liska", "tools", "out"):
            p.add_argument(name)
    sub.add_parser("sums").add_argument("directory")
    p = sub.add_parser("formula")
    for name in ("version", "sums", "out"):
        p.add_argument(name)
    args = parser.parse_args()
    try:
        if args.command == "tag":
            print("\n".join(f"{key}={value}" for key, value in parse_tag(args.tag).items()))
        elif args.command == "notes":
            sys.stdout.write(notes(args.version))
        elif args.command == "pack":
            print(pack(args.name, Path(args.liska), Path(args.tools), Path(args.out)))
        elif args.command in ("deb", "rpm"):
            build = deb if args.command == "deb" else rpm
            print(build(args.arch, args.version, Path(args.liska), Path(args.tools), Path(args.out)))
        elif args.command == "sums":
            print(sums(Path(args.directory)))
        else:
            Path(args.out).write_text(formula(args.version, Path(args.sums)), encoding="utf-8")
    except (ValueError, subprocess.CalledProcessError) as error:
        detail = getattr(error, "stderr", None)
        sys.exit(f"release.py: {error}" + (f"\n{detail.decode(errors='replace')}" if detail else ""))


if __name__ == "__main__":
    main()
