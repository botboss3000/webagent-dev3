"""Android 16 KB page alignment in crates/app-shell/package.py: the linker argument per target
and the readelf check that fails the build."""
import importlib.util
import json
import tempfile
import types
import unittest
import zipfile
from unittest import mock
from pathlib import Path

MODULE = Path(__file__).resolve().parents[1] / "crates/app-shell/package.py"
spec = importlib.util.spec_from_file_location("package_under_test", MODULE)
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


def listing(*aligns):
    rows = "".join(f"  LOAD           0x000000 0x0000000000000000 0x0000000000000000 0x001000 0x001000 R   {a}\n"
                   for a in aligns)
    return ("Program Headers:\n  Type           Offset   VirtAddr           PhysAddr           FileSiz  MemSiz   Flg Align\n"
            + rows + "  GNU_STACK      0x000000 0x0000000000000000 0x0000000000000000 0x000000 0x000000 RW  0\n")


class Alignment(unittest.TestCase):
    def test_every_android_target_gets_the_linker_argument_without_losing_its_own_flags(self):
        env = {"ANDROID_HOME": "/sdk", "NDK_HOME": "/sdk/ndk/27", "JAVA_HOME": "/jdk",
               "CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS": "-C opt-level=s"}
        package.android_env(env)
        self.assertEqual(env["CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS"], package.ANDROID_LINK_ARG)
        self.assertEqual(env["CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS"], "-C opt-level=s " + package.ANDROID_LINK_ARG)
        self.assertIn("max-page-size=16384", package.ANDROID_LINK_ARG)
        self.assertNotIn("RUSTFLAGS", env)

    def test_segments_below_16_kb_are_reported_and_output_without_loads_is_refused(self):
        self.assertEqual(package.unaligned_segments(listing("0x4000", "0x10000")), [])
        bad = package.unaligned_segments(listing("0x4000", "0x1000"))
        self.assertEqual(len(bad), 1)
        self.assertTrue(bad[0].endswith("0x1000"))
        with self.assertRaises(ValueError):
            package.unaligned_segments("not an ELF\n")

    def check(self, aligned):
        """check_page_alignment over an APK holding two libraries, with a fake readelf whose
        output depends on the library's file name."""
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            apk = folder / "app-universal-release-unsigned.apk"
            with zipfile.ZipFile(apk, "w") as archive:
                archive.writestr("lib/arm64-v8a/libgood.so", b"x")
                archive.writestr("lib/x86_64/libother.so", b"x")
                archive.writestr("assets/not-native.so.txt", b"x")
            # A stand-in for the readelf run, not a script: the broker's check container mounts /tmp noexec and
            # the tree read-only, so no written program can run there (12-21).
            calls = []
            def readelf(command, **kwargs):
                calls.append(command)
                self.assertEqual(command[:2], ["readelf-stand-in", "-lW"])
                self.assertTrue(kwargs.get("check"))
                text = listing(aligned) if command[2].endswith("libother.so") else listing("0x4000")
                return types.SimpleNamespace(returncode=0, stdout=text, stderr="")
            try:
                with mock.patch.object(package.subprocess, "run", readelf):
                    package.check_page_alignment([str(apk)], "readelf-stand-in")
            finally:
                # Both native libraries were read, the asset that only looks like one was not.
                self.assertEqual(sorted(Path(c[2]).name for c in calls), ["libgood.so", "libother.so"])

    def test_check_passes_when_every_library_is_aligned(self):
        self.check("0x4000")

    def test_check_fails_the_build_naming_the_library(self):
        with self.assertRaises(SystemExit) as raised:
            self.check("0x1000")
        self.assertIn("lib/x86_64/libother.so", str(raised.exception))
        self.assertNotIn("libgood", str(raised.exception))

    def test_check_fails_with_no_apk(self):
        with self.assertRaises(SystemExit):
            package.check_page_alignment([], "readelf")



class ProductName(unittest.TestCase):
    """The installers show the name in brand/brand.json, not the defaults in tauri.conf.json."""

    def test_build_settings_carry_the_name_and_keep_the_window(self):
        config = json.loads((MODULE.parent / "tauri.conf.json").read_text())
        named = package.brand_config("Test Name", config)
        self.assertEqual(named["productName"], "Test Name")
        [window], [before] = named["app"]["windows"], config["app"]["windows"]
        self.assertEqual(window, {**before, "title": "Test Name"})
        self.assertNotIn("WebAgent", json.dumps(named))
        self.assertNotIn("identifier", named)

    def test_android_titles_carry_the_name(self):
        text = ('<resources>\n    <string name="app_name">Old</string>\n'
                '    <string name="main_activity_title">Old</string>\n    <string name="other">Old</string>\n</resources>')
        named = package.android_strings(text, "Test Name")
        self.assertEqual((named.count(">Test Name<"), named.count(">Old<")), (2, 1))
        with self.assertRaises(ValueError):
            package.android_strings("<resources/>", "Test Name")

    def test_the_installed_app_holds_the_brand_folder(self):
        self.assertIn("brand", package.APP_FOLDERS)


if __name__ == "__main__":
    unittest.main()
