import hashlib
import sys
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


if __name__ == "__main__":
    unittest.main()
