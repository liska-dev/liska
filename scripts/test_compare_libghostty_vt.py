import tempfile
import unittest
from pathlib import Path

from scripts.compare_libghostty_vt import compare, vendored_files


class CompareTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.ours = self.root / "vendor/libghostty-vt"
        self.theirs = self.root / "upstream"
        for base in (self.ours, self.theirs):
            (base / "src").mkdir(parents=True)
            (base / "src/a.zig").write_text("same")
        (self.ours / "VERSION").write_text("1.0\n")

    def check(self):
        return compare(self.ours, self.theirs, vendored_files(self.root), "1.0")

    def test_matching_tree_passes_and_build_output_is_ignored(self):
        (self.ours / "zig-pkg").mkdir()
        (self.ours / "zig-pkg/x").write_text("download")
        self.assertEqual(self.check(), [])

    def test_changed_extra_and_wrong_version_files_are_reported(self):
        (self.ours / "src/a.zig").write_text("tampered")
        (self.ours / "src/b.zig").write_text("extra")
        (self.ours / "VERSION").write_text("2.0")
        self.assertEqual(
            self.check(),
            [
                "unexpected content: VERSION",
                "differs from upstream plus patches: src/a.zig",
                "not in upstream: src/b.zig",
            ],
        )


if __name__ == "__main__":
    unittest.main()
