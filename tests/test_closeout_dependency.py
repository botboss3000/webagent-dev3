import unittest

import test_admin_build as fixtures


class CloseoutDependencyTests(unittest.TestCase):
    """Seen 12-16: broker release e409ebd3 changed docs/build-audit.md between app release d5855784 and its closeout."""

    def moves(self, *args):
        return fixtures.host.scheduler_module.dependency_moves(*args)

    def test_docs_changed_only_by_a_later_broker_release_do_not_block(self):
        closure = ["v3/src/main.rs", "v3/docs/build-audit.md"]
        files = {"v3/src/main.rs": "a", "v3/docs/build-audit.md": "old"}
        active = {"v3/src/main.rs": "a", "v3/docs/build-audit.md": "new"}
        broker = {"operation": "host_service_deploy",
                  "changed_paths": ["v3/build-service/audit.py", "v3/build-service/host.py", "v3/docs/build-audit.md"]}
        self.assertEqual(self.moves(closure, files, active, [broker]), [])

    def test_a_doc_this_release_also_changed_does_not_block_after_a_broker_release(self):
        # The 12-16 case: the app release and the later broker release both changed docs/build-audit.md.
        closure = ["v3/src/main.rs", "v3/docs/build-audit.md"]
        files = {"v3/src/main.rs": "a", "v3/docs/build-audit.md": "released"}
        active = {"v3/src/main.rs": "a", "v3/docs/build-audit.md": "broker"}
        broker = {"operation": "host_service_deploy", "changed_paths": ["v3/build-service/host.py", "v3/docs/build-audit.md"]}
        self.assertEqual(self.moves(closure, files, active, [broker]), [])

    def test_a_doc_moved_without_a_broker_release_still_blocks(self):
        self.assertEqual(self.moves(["v3/docs/build-audit.md"], {"v3/docs/build-audit.md": "old"},
                                    {"v3/docs/build-audit.md": "new"}, []), ["v3/docs/build-audit.md"])

    def test_source_moved_by_any_release_blocks(self):
        closure = ["v3/src/main.rs", "v3/docs/x.md"]
        files = {"v3/src/main.rs": "a", "v3/docs/x.md": "old"}
        active = {"v3/src/main.rs": "b", "v3/docs/x.md": "new"}
        app = {"operation": "deploy", "changed_paths": ["v3/src/main.rs", "v3/docs/x.md"]}
        self.assertEqual(self.moves(closure, files, active, [app]), ["v3/docs/x.md", "v3/src/main.rs"])

    def test_nothing_moved_accepts(self):
        self.assertEqual(self.moves(["v3/src/main.rs"], {"v3/src/main.rs": "a"}, {"v3/src/main.rs": "a"}, []), [])


if __name__ == "__main__":
    unittest.main()
