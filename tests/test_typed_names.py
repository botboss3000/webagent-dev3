"""The release check that stops newly typed product names and addresses (release.typed_names)."""
import importlib.util
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("typed_names_release", ROOT / "build-service/release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

BRAND = {"v3/brand/brand.json": {"name": "Newname", "site": "https://newname.example", "app": "https://app.newname.example",
                                     "source": "https://code.example/owner/newname"},
         "v3/brand/typed-names.json": {"names": ["Oldname"], "allowed": {"Oldname-Session:": "Code reads it."}}}


def tree(**files):
    return {**{path: (0o644, json.dumps(value).encode()) for path, value in BRAND.items()},
            **{path: (0o644, text.encode()) for path, text in files.items()}}


class TypedNames(unittest.TestCase):
    def found(self, text, path="v3/src/a.rs", base=None):
        base = tree(**(base or {}))
        return release.typed_names(sorted({path, *base} - set(BRAND)), {**base, **tree(**{path: text})}, base)

    def test_a_new_name_former_name_or_address_is_named_by_file_and_line(self):
        for text in ('let a = 1;\nsay("Newname is ready");', 'let a = 1;\nsay("Oldname");', 'let a = 1;\nget("https://newname.example/x");',
                     'let a = 1;\nget("https://code.example/owner/newname");'):
            self.assertEqual(self.found(text), ["src/a.rs:2"], text)
        self.assertEqual(self.found("About\nAsk Newname.", "v3/abilities/G/a/skills/a.skill.md"), ["abilities/G/a/skills/a.skill.md:2"])

    def test_other_words_comments_tests_and_kept_texts_pass(self):
        for text in ("Newnames();", "OldnameWidget();", "// Newname does this", '"Oldname-Session: x"',
                     'let a = 1;\n#[cfg(test)]\nmod tests {\n    say("Newname");\n}\n'):
            self.assertEqual(self.found(text), [], text)
        self.assertEqual(self.found("# Newname", "v3/tools/a.py"), [])
        for path in ("v3/tests/test_a.py", "v3/crates/a/src/a_tests.rs", "v3/crates/a/tests/a.rs", "v3/docs/a.md", "v3/web/a.js", "v3/src/a.png"):
            self.assertEqual(self.found('say("Newname")', path), [], path)

    def test_text_that_was_already_there_or_moved_passes(self):
        old = {"v3/src/b.rs": 'say("Newname");\n'}
        self.assertEqual(self.found('fn moved() {\n    say("Newname");\n}', base=old), [])
        self.assertEqual(self.found('say("Newname again");', base=old), ["src/a.rs:1"])

    def test_a_missing_or_broken_brand_folder_stops_nothing(self):
        files = {"v3/src/a.rs": (0o644, b'say("Newname");')}
        self.assertEqual(release.typed_names(["v3/src/a.rs"], files, {}), [])
        self.assertEqual(release.typed_names(["v3/src/a.rs"], {**files, "v3/brand/brand.json": (0o644, b"{")}, {}), [])

    @unittest.skipUnless((ROOT / "brand/brand.json").is_file(), "needs brand/, which the broker gate runs on the whole tree")
    def test_the_shipped_exceptions_read_and_say_why(self):
        rules = json.loads((ROOT / "brand/typed-names.json").read_text())
        self.assertTrue(rules["names"] and all(rules["allowed"].values()))
        files = {"v3/brand/" + name: (0o644, (ROOT / "brand" / name).read_bytes()) for name in ("brand.json", "typed-names.json")}
        files["v3/src/a.rs"] = (0o644, b'say("' + json.loads((ROOT / "brand/brand.json").read_text())["name"].encode() + b'");')
        self.assertEqual(release.typed_names(["v3/src/a.rs"], files, {}), ["src/a.rs:1"])


if __name__ == "__main__":
    unittest.main()
