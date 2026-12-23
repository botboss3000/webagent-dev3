"""#476: a failed job names which failing tests are not the change's doing (failing_on_published,
passed_alone), and a missed old_text in a private draft edit has its own kind instead of one guessed
from the quoted file line (build-service/README.md "Failing tests the change did not cause")."""
import unittest

import test_queue_merge as qm

host = qm.host


class TestFaultLists(unittest.TestCase):
    def test_lists_are_byte_identical_subsets_of_failing_tests_in_order(self):
        long_name = "engine::runtime::tests::" + "x" * 200
        job = {"failing_tests": ["a::pre", "b::flaky", "c::mine", long_name[:160]],
               "rust_test_base": {"status": "compared", "tests": {"a::pre": "failed", "b::flaky": "passed",
                                                                  "c::mine": "passed", long_name: "failed"}},
               "rust_test_rerun": {"status": "rerun", "tests": {"a::pre": "failed", "b::flaky": "passed",
                                                                "c::mine": "failed"}}}
        lists = host.test_fault_lists(job)
        self.assertEqual(lists["failing_on_published"], ["a::pre", long_name[:160]])
        self.assertEqual(lists["passed_alone"], ["b::flaky"])
        for names in lists.values():
            self.assertTrue(set(names) <= set(job["failing_tests"]))

    def test_not_measured_leaves_the_lists_out(self):
        self.assertEqual(host.test_fault_lists({"failing_tests": ["a"]}), {})
        self.assertEqual(host.test_fault_lists({"failing_tests": ["a"],
                                                "rust_test_base": {"status": "unavailable", "tests": {}}}), {})

    def test_cut_at_twenty_like_failing_tests(self):
        names = ["t%02d" % n for n in range(30)]
        job = {"failing_tests": names, "rust_test_base": {"tests": {name: "failed" for name in names}}}
        self.assertEqual(host.test_fault_lists(job)["failing_on_published"], names[:20])


class DraftEditKinds(unittest.TestCase):
    def test_a_missed_old_text_is_not_found_whatever_the_nearest_line_says(self):
        before = "let timeout = locked_permission_stale();\n"
        with self.assertRaises(ValueError) as caught:
            host.text_edit_span(before, "old_text", "let timeout = locked_permission_stal();", "x", [])
        self.assertEqual(host.rejection_kind(caught.exception, str(caught.exception)), "old_text_not_found")
        self.assertFalse(host.rejection_kind_guessed(caught.exception))

    def test_two_matches_are_ambiguous(self):
        with self.assertRaises(ValueError) as caught:
            host.text_edit_span("a\na\n", "old_text", "a", "b", [])
        self.assertEqual(host.rejection_kind(caught.exception, str(caught.exception)), "ambiguous_match")

    def test_a_kind_read_from_text_is_marked_guessed(self):
        error = ValueError("the lock timed out")
        self.assertEqual(host.rejection_kind(error, str(error)), "timeout")
        self.assertTrue(host.rejection_kind_guessed(error))


if __name__ == "__main__":
    unittest.main()
