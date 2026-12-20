import hashlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402


class ReleaseTest(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.temp)
        self.liska = self.temp / "liska"
        self.tools = self.temp / "liska-tools"
        self.liska.write_bytes(b"\x7fELF liska")
        self.tools.write_bytes(b"\x7fELF tools")

    def test_a_tag_names_the_version_of_both_workspaces(self) -> None:
        version = release.cargo_version(release.ROOT / "Cargo.toml")
        self.assertEqual(version, release.cargo_version(release.ROOT / "tools" / "Cargo.toml"))
        stable = release.parse_tag(f"v{version}")
        self.assertEqual((stable["channel"], stable["prerelease"], stable["full"]), ("stable", "false", version))
        trial = release.parse_tag(f"v{version}-rc.2")
        self.assertEqual((trial["channel"], trial["build_id"], trial["prerelease"]), ("rc", "2", "true"))
        self.assertEqual(trial["full"], f"{version}-rc.2")
        for wrong in ("0.1.0", "v0.1", f"v{version}-beta.1", "v9.9.9"):
            with self.assertRaises(ValueError, msg=wrong):
                release.parse_tag(wrong)

    def test_notes_are_the_versions_own_section(self) -> None:
        changelog = self.temp / "CHANGELOG.md"
        changelog.write_text("# Changes\n\n## 0.2.0\n\n- Newer.\n\n## 0.1.0 (first)\n\n- First.\n- Second.\n", encoding="utf-8")
        self.assertEqual(release.notes("0.1.0", changelog), "- First.\n- Second.\n")
        self.assertEqual(release.notes("0.2.0", changelog), "- Newer.\n")
        with self.assertRaises(ValueError):
            release.notes("0.3.0", changelog)
        # The real changelog has a section for the version in Cargo.toml.
        self.assertTrue(release.notes(release.cargo_version(release.ROOT / "Cargo.toml")).strip())

    def test_an_archive_holds_both_programs_side_by_side(self) -> None:
        out = release.pack("linux-x64", self.liska, self.tools, self.temp)
        self.assertEqual(out.name, "liska-linux-x64.tar.gz")
        with tarfile.open(out) as archive:
            members = {m.name: m for m in archive.getmembers()}
            self.assertEqual(set(members), {"liska", "liska-tools", "LICENSE", "NOTICE", "README.md"})
            self.assertEqual(members["liska"].mode, 0o755)
            self.assertEqual(members["liska-tools"].mode, 0o755)
            self.assertEqual(members["LICENSE"].mode, 0o644)
            self.assertEqual(archive.extractfile("liska-tools").read(), b"\x7fELF tools")

    def test_a_trial_version_sorts_before_the_release(self) -> None:
        self.assertEqual(release.package_version("0.1.0-rc.1"), "0.1.0~rc.1")
        self.assertEqual(release.package_version("0.1.0"), "0.1.0")

    @unittest.skipUnless(shutil.which("dpkg-deb"), "dpkg-deb is not installed")
    def test_a_deb_puts_both_programs_in_usr_bin(self) -> None:
        out = release.deb("amd64", "0.1.0-rc.1", self.liska, self.tools, self.temp)
        self.assertEqual(out.name, "liska_0.1.0~rc.1_amd64.deb")
        field = lambda name: subprocess.run(["dpkg-deb", "-f", str(out), name], capture_output=True, text=True, check=True).stdout.strip()
        self.assertEqual((field("Package"), field("Version"), field("Architecture")), ("liska", "0.1.0~rc.1", "amd64"))
        listing = subprocess.run(["dpkg-deb", "-c", str(out)], capture_output=True, text=True, check=True).stdout
        for line in ("-rwxr-xr-x root/root", "./usr/bin/liska\n", "./usr/bin/liska-tools\n", "./usr/share/doc/liska/LICENSE"):
            self.assertIn(line, listing)

    @unittest.skipUnless(shutil.which("rpmbuild"), "rpmbuild is not installed")
    def test_an_rpm_puts_both_programs_in_usr_bin(self) -> None:
        out = release.rpm("x86_64", "0.1.0-rc.1", self.liska, self.tools, self.temp)
        self.assertEqual(out.name, "liska-0.1.0~rc.1-1.x86_64.rpm")
        listing = subprocess.run(["rpm", "-qlp", str(out)], capture_output=True, text=True, check=True).stdout.split()
        self.assertIn("/usr/bin/liska", listing)
        self.assertIn("/usr/bin/liska-tools", listing)

    def test_sums_cover_every_file_but_themselves(self) -> None:
        folder = self.temp / "out"
        folder.mkdir()
        (folder / "b.zip").write_bytes(b"b")
        (folder / "a.tar.gz").write_bytes(b"a")
        out = release.sums(folder)
        expected = "".join(f"{hashlib.sha256(d).hexdigest()}  {n}\n" for n, d in (("a.tar.gz", b"a"), ("b.zip", b"b")))
        self.assertEqual(out.read_text(), expected)
        self.assertEqual(release.sums(folder).read_text(), expected)

    def test_the_formula_downloads_the_right_archive_for_each_mac_and_linux(self) -> None:
        folder = self.temp / "out"
        folder.mkdir()
        for name in release.ARCHIVES.values():
            (folder / name).write_bytes(name.encode())
        text = release.formula("0.1.0", release.sums(folder))
        self.assertIn('version "0.1.0"', text)
        for (system, cpu), name in release.ARCHIVES.items():
            digest = hashlib.sha256(name.encode()).hexdigest()
            self.assertIn(f"releases/download/v0.1.0/{name}\"\n      sha256 \"{digest}\"", text)
        self.assertLess(text.index("on_macos"), text.index("on_linux"))
        self.assertIn('bin.install "liska", "liska-tools"', text)
        (folder / "liska-linux-arm64.tar.gz").unlink()
        with self.assertRaisesRegex(ValueError, "liska-linux-arm64"):
            release.formula("0.1.0", release.sums(folder))


if __name__ == "__main__":
    unittest.main()
