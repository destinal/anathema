#!/usr/bin/env python3
"""python3 tools/release/test_check_released.py"""
import importlib.util, os, unittest

spec = importlib.util.spec_from_file_location("check_released", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check-released.py"))
c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(c)

FILES = [{"path": "/a", "old": ["w3", "n"], "new": "x"}]
ROWS = [["0.1.3", "wifi", "/a", "w3"], ["0.1.3", "no-wifi", "/a", "n"]]
TAGS = ["installer-v0.0.0-test", "installer-v0.1.3"]


class Released(unittest.TestCase):
    def test_all_there(self):
        self.assertEqual(c.problems(FILES, ROWS, TAGS, "0.2.0"), [])

    def test_hash_not_taken(self):
        bad = c.problems([{"path": "/a", "old": ["w3"], "new": "x"}], ROWS, TAGS, "0.2.0")
        self.assertEqual(len(bad), 1)
        self.assertIn("no-wifi", bad[0])

    def test_a_later_release_without_rows(self):
        bad = c.problems(FILES, ROWS, TAGS + ["installer-v0.1.5"], "0.2.0")
        self.assertEqual([b.split(":")[0] for b in bad], ["0.1.5 (wifi)", "0.1.5 (no-wifi)"])

    def test_a_variant_left_out(self):
        self.assertIn("no-wifi", c.problems(FILES, ROWS[:1], TAGS, "0.2.0")[0])

    def test_the_version_itself_is_not_due(self):
        self.assertEqual(c.problems(FILES, ROWS, TAGS + ["installer-v0.2.0"], "0.2.0"), [])


if __name__ == "__main__":
    unittest.main()
