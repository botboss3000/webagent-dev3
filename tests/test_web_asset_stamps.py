import hashlib
import re
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "build-service"))
import release  # noqa: E402


def h(data):
    return hashlib.sha256(data).hexdigest()[:12]


class WebAssetStampTests(unittest.TestCase):
    def files(self, css=b"body{}"):
        return {
            "v3/web/index.html": (0o644, b'<link href="/web/a.css?v=dev"><script src="/web/b.js?v=dev"></script>'
                                         b'<script src="/web/vendor/x.js"></script><link href="/web/gone.css?v=dev">'),
            "v3/web/embed/embed.html": (0o644, b'<link href="/web/a.css?v=dev">'),
            "v3/web/a.css": (0o644, css),
            "v3/web/b.js": (0o644, b"run()"),
            "v3/web/shell/version.js": (0o644, b"export const WEB_ASSET_VERSION = 'dev';\n"),
            "v3/src/main.rs": (0o644, b"fn main(){}"),
        }

    def test_release_stamps_are_per_file_content_hashes(self):
        source = self.files()
        stamped = release.stamp_web_assets(source)
        index = stamped["v3/web/index.html"][1]
        self.assertIn(b"/web/a.css?v=" + h(b"body{}").encode(), index)
        self.assertIn(b"/web/b.js?v=" + h(b"run()").encode(), index)
        self.assertIn(b'"/web/vendor/x.js"', index)
        self.assertIn(b"/web/gone.css?v=dev", index)
        self.assertEqual(stamped["v3/web/embed/embed.html"][1], b'<link href="/web/a.css?v=' + h(b"body{}").encode() + b'">')
        self.assertEqual(source["v3/web/index.html"][1].count(b"?v=dev"), 3)
        self.assertEqual(stamped["v3/src/main.rs"], source["v3/src/main.rs"])

    def test_only_changed_file_and_version_move(self):
        first = release.stamp_web_assets(self.files())
        again = release.stamp_web_assets(self.files())
        self.assertEqual(first, again)
        second = release.stamp_web_assets(self.files(css=b"body{color:red}"))
        self.assertIn(b"/web/b.js?v=" + h(b"run()").encode(), second["v3/web/index.html"][1])
        self.assertNotEqual(first["v3/web/index.html"], second["v3/web/index.html"])
        version = first["v3/web/shell/version.js"][1]
        self.assertRegex(version, rb"WEB_ASSET_VERSION = '[0-9a-f]{12}';")
        self.assertNotEqual(version, second["v3/web/shell/version.js"][1])

    def test_module_imports_get_the_release_stamp(self):
        files = self.files()
        files["v3/web/c/c.js"] = (0o644, b"import { x } from '../b.js';\nimport('./gone.js');\n"
                                          b"import(`./p/${n}.js`);\nimport '/web/b.js';")
        files["v3/web/vendor/v.js"] = (0o644, b"import '../b.js';")
        stamped = release.stamp_web_assets(files)
        version = re.search(rb"'([0-9a-f]{12})'", stamped["v3/web/shell/version.js"][1]).group(1)
        self.assertEqual(stamped["v3/web/c/c.js"][1],
                         b"import { x } from '../b.js?v=" + version + b"';\nimport('./gone.js');\n"
                         b"import(`./p/${n}.js?v=" + version + b"`);\nimport '/web/b.js?v=" + version + b"';")
        self.assertEqual(stamped["v3/web/vendor/v.js"], files["v3/web/vendor/v.js"])
        self.assertEqual(stamped["v3/web/b.js"], files["v3/web/b.js"])


    def test_page_stamp_follows_the_served_bytes_when_only_imports_moved(self):
        # shell.js's source is unchanged, but another web file changed, so its import stamps
        # (and so its served bytes) differ: the page must point at a new URL, or a browser keeps
        # the immutable old shell.js and every old module it imports.
        def files(css):
            value = self.files(css=css)
            value["v3/web/index.html"] = (0o644, b'<script src="/web/shell/shell.js?v=dev"></script>')
            value["v3/web/shell/shell.js"] = (0o644, b"import './version.js';\n")
            return value
        first, second = (release.stamp_web_assets(files(css)) for css in (b"body{}", b"body{color:red}"))
        for stamped in (first, second):
            served = stamped["v3/web/shell/shell.js"][1]
            self.assertIn(b"/web/shell/shell.js?v=" + h(served).encode(), stamped["v3/web/index.html"][1])
        self.assertNotEqual(first["v3/web/shell/shell.js"][1], second["v3/web/shell/shell.js"][1])
        self.assertNotEqual(first["v3/web/index.html"][1], second["v3/web/index.html"][1])

    def test_ui_fixture_copy_loses_the_import_stamps(self):
        files = self.files()
        files["v3/web/c/c.js"] = (0o644, b"import { x } from '../b.js';\nimport(`./p/${n}.js`);")
        stamped = release.stamp_web_assets(files)
        with tempfile.TemporaryDirectory() as folder:
            for name, (_, data) in stamped.items():
                path = Path(folder) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                path.chmod(0o444)
            release.unstamp_web_tree(Path(folder) / "v3/web")
            self.assertEqual((Path(folder) / "v3/web/c/c.js").read_bytes(), files["v3/web/c/c.js"][1])
            self.assertEqual((Path(folder) / "v3/web/shell/version.js").read_bytes(), files["v3/web/shell/version.js"][1])

    def test_ui_fixture_copy_and_saved_passes_ignore_page_stamps(self):
        """12-31 ea10f6da: the stamps in index.html alone made 15 page tests run again at the end of the release."""
        def unstamped(files):
            with tempfile.TemporaryDirectory() as folder:
                web = Path(folder) / "v3/web"
                for name, (_, data) in files.items():
                    path = Path(folder) / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(data)
                    path.chmod(0o444)
                plain = release.web_unstamper(web)
                compared = {name: plain(name.removeprefix("v3/web/"), (Path(folder) / name).read_bytes()) for name in release.WEB_STAMPED}
                release.unstamp_web_tree(web)
                self.assertEqual({name: (Path(folder) / name).read_bytes() for name in release.WEB_STAMPED}, compared)
                return compared
        page = b'<script src="/web/shell/shell.js?v=dev"></script><a href="/web/gone.js?v=7">'
        source = self.files()
        source["v3/web/shell/shell.js"] = (0o644, b"import './version.js';\n")
        for name in release.WEB_STAMPED:
            source[name] = (0o644, page)
        stamped = release.stamp_web_assets(source)
        self.assertNotEqual(stamped["v3/web/index.html"][1], page)
        self.assertEqual(unstamped(stamped), unstamped(source))
        self.assertEqual(unstamped(stamped)["v3/web/index.html"], page, "a stamp the release did not set stays")
        source["v3/web/index.html"] = (0o644, page + b"<p>")
        self.assertNotEqual(unstamped(release.stamp_web_assets(source)), unstamped(stamped), "a real change still differs")


if __name__ == "__main__":
    unittest.main()
