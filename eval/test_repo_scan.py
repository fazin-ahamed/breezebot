"""Offline regression tests for the exact Instabox helper embedded by Rust."""
from pathlib import Path
import runpy
import tempfile
import unittest

reader = runpy.run_path(str(Path(__file__).resolve().parents[1] / "src/repo_scan.py"))
git, scan = reader["git"], reader["scan"]


class RepoScan(unittest.TestCase):
    def test_pinned_tree_and_pagination(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, "init", "-q")
            for i in range(100):
                (root / f"example{i}.rs").write_text("first line\nexample_call()\n")
            (root / "z-last.rs").write_text("unique_term()\n")
            (root / ".env").write_text("unique_term")
            (root / "secret.key").write_text("unique_term")
            (root / "binary").write_bytes(b"unique_term\x00")
            (root / "link").symlink_to("z-last.rs")
            git(root, "add", "-f", ".")
            tree = git(root, "write-tree").decode().strip()
            (root / "z-last.rs").write_text("unstaged edit")
            report = scan(root, tree, ["unique_term"], 0)
            self.assertEqual(report["searched"], 101)
            self.assertEqual(report["rows"], [["z-last.rs", 1, "unique_term()"]])
            first = scan(root, tree, ["example_call"], 0)
            self.assertEqual(first["matches"], 100)
            second = scan(root, tree, ["example_call"], len(first["rows"]))
            self.assertEqual(len({p for p, _, _ in first["rows"] + second["rows"]}), 72)

    def test_invalid_target_rejected_before_git(self):
        for repo, rev in [("../x", ""), ("org/name;bad", ""), ("org/name", "-other")]:
            with self.assertRaises(ValueError):
                reader["checkout"](None, repo, rev)


if __name__ == "__main__":
    unittest.main()
