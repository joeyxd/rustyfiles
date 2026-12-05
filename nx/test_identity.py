import contextlib
import io
import os
import tempfile
import unittest

import identity
from identity import Rule, code, run, text


class Tree(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = self._tmp.name
        self.addCleanup(self._tmp.cleanup)

    def put(self, rel, data):
        path = os.path.join(self.root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)

    def get(self, rel):
        with open(os.path.join(self.root, rel), "rb") as f:
            return f.read()

    def go(self, rules, check=False):
        out = io.StringIO()
        return run(self.root, rules, check=check, out=out), out.getvalue()


class CountsAndWrites(Tree):
    def test_a_count_that_does_not_hold_writes_nothing_and_exits_1(self):
        self.put("a.txt", b"one rustyfiles two\n")
        self.put("b.txt", b"nothing here\n")
        rules = [text("fine", "a.txt", "rustyfiles", "nitro-explorer", 1), text("wrong count", "b.txt", "absent", "x", 1)]
        status, report = self.go(rules)
        self.assertEqual(status, 1)
        self.assertEqual(self.get("a.txt"), b"one rustyfiles two\n")
        self.assertIn("MISMATCH", report)
        self.assertIn("expected 1 | actual 0", report)

    def test_a_count_off_by_one_either_way_is_a_mismatch(self):
        self.put("a.txt", b"x x\n")
        for expected in (1, 3):
            status, _ = self.go([text("r", "a.txt", "x", "y", expected)])
            self.assertEqual(status, 1)
        self.assertEqual(self.get("a.txt"), b"x x\n")

    def test_a_minimum_count_holds_above_the_minimum_and_not_below(self):
        self.put("a.txt", b"x x x\n")
        self.assertEqual(self.go([text("r", "a.txt", "x", "y", "4+")])[0], 1)
        self.assertEqual(self.go([text("r", "a.txt", "x", "y", "3+")])[0], 0)
        self.assertEqual(self.get("a.txt"), b"y y y\n")

    def test_check_writes_nothing(self):
        self.put("a.txt", b"rustyfiles\n")
        status, report = self.go([text("r", "a.txt", "rustyfiles", "nitro-explorer", 1)], check=True)
        self.assertEqual(status, 0)
        self.assertEqual(self.get("a.txt"), b"rustyfiles\n")
        self.assertIn("would change", report)


class SecondRun(Tree):
    def test_a_second_run_is_a_no_op_that_exits_0(self):
        self.put("a.txt", b"rustyfiles and rustyfiles\n")
        rules = [text("name", "a.txt", "rustyfiles", "nitro-explorer", 2), Rule("regex", "a.txt", r"and(?! more)", "and more", 1, regex=True)]
        self.assertEqual(self.go(rules)[0], 0)
        first = self.get("a.txt")
        status, report = self.go(rules)
        self.assertEqual(status, 0)
        self.assertEqual(self.get("a.txt"), first)
        self.assertEqual(first, b"nitro-explorer and more nitro-explorer\n")
        self.assertEqual(report.count("applied  "), 2)
        status, report = self.go(rules, check=True)
        self.assertEqual((status, report.count("applied  ")), (0, 2))

    def test_a_rule_whose_new_text_holds_the_old_one_is_refused(self):
        with self.assertRaises(ValueError):
            text("loops", "a.txt", "x", "xx", 1)


class Bytes(Tree):
    def test_crlf_and_lf_lines_both_survive_a_replacement(self):
        before = b"let a = \"rustyfiles\";\r\nlet b = \"rustyfiles\";\nlast rustyfiles"
        self.put("crates/x/src/a.rs", before)
        self.assertEqual(self.go([code("name", '"rustyfiles"', '"nitro-explorer"', 2)])[0], 0)
        self.assertEqual(self.get("crates/x/src/a.rs"), b"let a = \"nitro-explorer\";\r\nlet b = \"nitro-explorer\";\nlast rustyfiles")

    def test_other_bytes_are_kept(self):
        data = "// çı\n\"rustyfiles\" ü\r\n".encode() + bytes([0xFF, 0xFE, 0x00])
        self.put("crates/x/src/a.rs", data)
        self.assertEqual(self.go([code("name", '"rustyfiles"', '"nitro-explorer"', 1)])[0], 0)
        self.assertEqual(self.get("crates/x/src/a.rs"), data.replace(b'"rustyfiles"', b'"nitro-explorer"'))

    def test_a_code_rule_leaves_comments_translated_texts_and_includes_alone(self):
        src = (
            b"// rustyfiles in a comment\n"
            b"/// rustyfiles in a doc comment\n"
            b'let a = t!("rustyfiles open");\n'
            b'let b = include_str!("../assets/rustyfiles.svg");\n'
            b'let c = "rustyfiles"; // rustyfiles\n'
            b'let d = "rustyfiles";\n'
        )
        self.put("crates/x/src/a.rs", src)
        self.assertEqual(self.go([code("name", "rustyfiles", "nitro-explorer", 2)])[0], 0)
        self.assertEqual(
            self.get("crates/x/src/a.rs"),
            src.replace(b'let c = "rustyfiles"', b'let c = "nitro-explorer"').replace(b'let d = "rustyfiles"', b'let d = "nitro-explorer"'),
        )

    def test_an_excluded_file_is_not_touched(self):
        self.put("crates/rf-core/src/a.rs", b'"rustyfiles"\n')
        self.put("crates/x/src/a.rs", b'"rustyfiles"\n')
        rules = [code("name", '"rustyfiles"', '"nitro-explorer"', 1, exclude=("crates/rf-core/*",))]
        self.assertEqual(self.go(rules)[0], 0)
        self.assertEqual(self.get("crates/rf-core/src/a.rs"), b'"rustyfiles"\n')


class Anchors(Tree):
    def test_a_code_rule_anchored_on_line_start_and_end_matches_inside_a_file(self):
        self.put("crates/x/a.rs", b"actions!(\n    rustyfiles,\r\n    [\n")
        rule = code("anchored", r"(?<=^    )rustyfiles(?=,\r?$)", "nitro_explorer", 1, globs="crates/*.rs", regex=True, exclude=())
        self.assertEqual(self.go([rule])[0], 0)
        self.assertEqual(self.get("crates/x/a.rs"), b"actions!(\n    nitro_explorer,\r\n    [\n")

    def test_root_flag_points_the_script_at_another_tree(self):
        self.put("a.txt", b"rustyfiles\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            status = identity.main(["--root", self.root], rules=[text("name", "a.txt", "rustyfiles", "nitro-explorer", 1)], root="nowhere")
        self.assertEqual(status, 0)
        self.assertEqual(self.get("a.txt"), b"nitro-explorer\n")


class TheRealRules(unittest.TestCase):
    def test_every_rule_of_the_script_is_well_formed(self):
        names = [r.name for r in identity.RULES]
        self.assertEqual(len(names), len(set(names)))
        self.assertTrue(all(r.expected >= 0 for r in identity.RULES))


if __name__ == "__main__":
    unittest.main()
