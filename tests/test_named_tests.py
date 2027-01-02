"""A named test that does not exist is refused before a check is queued; a doubtful one is only mentioned."""
import tempfile
import time
import unittest
from pathlib import Path

import test_admin_build as fixtures

executor = fixtures.host.executor_module


class NamedTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(); self.addCleanup(tmp.cleanup); self.tree = Path(tmp.name)
        self.write("crates/modules/links/src/lib.rs", "mod tests {\n #[test]\n fn saves_a_link() {}\n made!(made_by_macro);\n}\n")
        self.write("web/chat/a.browser.test.mjs", "test('opens the menu', () => {});\ntest(\"it\\'s closed\", {timeout: 5}, () => {});\n")
        self.write("web/chat/b.test.mjs", "for (const n of names) test(`size ${n}`, () => {});\ntest('plain', () => {});\n")
        self.write("web/chat/c.test.mjs", "import { suite } from './helper.mjs';\ntest('plain', () => {});\n")
        self.write("web/chat/helper.mjs", "import test from 'node:test';\n")
        self.write("tests/test_a.py", "import unittest\nfrom test_b import Base\nclass Own(unittest.TestCase):\n    def test_one(self): pass\n"
                   "class Child(Own):\n    def test_two(self): pass\nclass Far(Base):\n    def test_three(self): pass\n")

    def write(self, name, text):
        path = self.tree / name; path.parent.mkdir(parents=True, exist_ok=True); path.write_text(text)

    def look(self, **named):
        return executor.missing_tests(self.tree, **named)

    def test_what_exists_is_neither_refused_nor_mentioned(self):
        page = "v3/web/chat/a.browser.test.mjs"
        self.assertEqual(self.look(rust=["saves_a", "tests::", "links::tests::saves_a_link", "inks"],
                                   pages=[(page, None), (page, "opens the menu"), (page, "it's closed"), ("v3/web/chat/b.test.mjs", "plain")],
                                   python=["test_a", "test_a.Own", "test_a.Own.test_one", "test_a.Child.test_one", "test_a.Base"]), (None, None))

    def test_what_cannot_exist_is_refused_with_the_nearest_names(self):
        for named, what, near in (
                (dict(rust=["saves_a_lnik"]), "test saves_a_lnik", "saves_a_link"),
                (dict(rust=["saves_a_link", "tests::saves_two"]), "test tests::saves_two", ""),
                (dict(pages=[("v3/web/chat/a.test.mjs", None)]), "file web/chat/a.test.mjs", "web/chat/"),
                (dict(pages=[("v3/web/pages/a.browser.test.mjs", None)]), "file web/pages/a.browser.test.mjs", "web/chat/a.browser.test.mjs"),
                (dict(pages=[("v3/web/chat/a.browser.test.mjs", "opens a menu")]), "a.browser.test.mjs::opens a menu", "opens the menu"),
                (dict(python=["test_aa"]), "file tests/test_aa.py", "test_a"),
                (dict(python=["test_a.Ownn"]), "class tests/test_a.py::Ownn", "Own"),
                (dict(python=["test_a.Child.test_on"]), "test tests/test_a.py::Child.test_on", "test_one")):
            with self.subTest(named):
                refusal, note = self.look(**named)
                self.assertIn("Not in this task's source: ", refusal); self.assertIn(what, refusal); self.assertIn(near, refusal)
                self.assertIn("Nothing was started", refusal); self.assertIsNone(note)

    def test_a_name_that_may_be_made_at_run_time_is_only_mentioned(self):
        for named in (dict(rust=["made_by_macro"]), dict(pages=[("v3/web/chat/b.test.mjs", "size 4")]),
                      dict(pages=[("v3/web/chat/c.test.mjs", "from the helper")]), dict(python=["test_a.Far.test_inherited"])):
            with self.subTest(named):
                refusal, note = self.look(**named)
                self.assertIsNone(refusal); self.assertIn("may be made while the tests run", note)

    def test_a_name_written_with_a_character_code_is_never_refused(self):
        self.write("web/chat/d.test.mjs", "test('the website\\u2019s card', () => {});\ntest('two\\nlines', () => {});\n")
        for name in ("the website\u2019s card", "two\nlines", "other"):
            refusal, note = self.look(pages=[("v3/web/chat/d.test.mjs", name)])
            self.assertIsNone(refusal); self.assertIn("may be made while the tests run", note)

    def test_a_long_text_full_of_escapes_is_read_at_once(self):
        self.write("web/chat/e.test.mjs", "test('plain', () => {});\nassert.ok(/x/.test('" + "\\n" * 5000 + "' + tail));\n")
        started = time.monotonic()
        self.look(pages=[("v3/web/chat/e.test.mjs", "plain"), ("v3/web/chat/e.test.mjs", "gone")])
        self.assertLess(time.monotonic() - started, 1)

    def test_a_test_file_that_does_not_parse_and_a_tree_without_rust_give_no_verdict(self):
        self.write("tests/test_broken.py", "class X(:\n")
        (self.tree / "crates/modules/links/src/lib.rs").unlink()
        self.assertEqual(self.look(python=["test_broken.X.test_y"], rust=["anything"]), (None, None))


if __name__ == "__main__":
    unittest.main()
