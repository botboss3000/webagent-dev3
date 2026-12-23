import hashlib
import json
from pathlib import Path
import unittest
import test_admin_build as fixtures
from test_admin_build import context, host

class TaskFileTests(unittest.TestCase):
    setUp = fixtures.BuildTests.setUp
    tearDown = fixtures.BuildTests.tearDown
    call = fixtures.BuildTests.call

    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.runner.blob = context(extra={"v3/docs/example.md": "alpha\nbeta\ngamma\n", "v3/src/sample.rs": "fn main() {}\n"})

    def read(self, task="task-files-01", path="docs/example.md"):
        return self.call("file_read", {"task_id":task,"path":path})

    def edit(self, read, request="task-edit-01", **extra):
        return self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],
            "old_text":"alpha\nbeta", "new_text":"changed\nsecond",
            "request_id":request, "expected_inputs_sha256":read["workspace_inputs_sha256"], **extra})

    def test_read_autocreates_and_multiline_edit_is_isolated(self):
        read=self.read()
        self.assertTrue(read["task_created"])
        result=self.edit(read)
        self.assertEqual(result["status"],"success")
        self.assertEqual(self.read()["lines"],["changed","second","gamma"])
        self.assertNotIn(b"changed",self.runner.blob)
        self.assertEqual(self.broker.jobs,{})
        self.assertEqual(self.runner.calls,[])

    def test_write_autocreates_without_begin_and_supports_no_final_newline(self):
        result=self.call("file_write", {"task_id":"write-files-01","path":"docs/new.md",
            "content":"new file", "request_id":"write-request-01"})
        self.assertTrue(result["task_created"])
        read=self.read("write-files-01","docs/new.md")
        self.assertEqual(read["lines"],["new file"])
        result=self.call("file_write", {"task_id":read["task_id"],"path":read["path"],
            "content":"replacement\n", "request_id":"write-request-02",
            "expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertEqual(result["status"],"success")
        self.assertEqual(self.read(read["task_id"],read["path"])["lines"],["replacement"])

    def test_edit_during_a_running_check_warns_it_goes_stale(self):
        read=self.read()
        self.assertNotIn("warning",self.edit(read))
        self.broker.jobs["c380c32b-0000"]={"job_id":"c380c32b-0000","task_id":read["task_id"],"operation":"check","status":"running","user_id":self.trusted["user_id"]}
        read=self.read()
        result=self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],"old_text":"gamma","new_text":"third",
            "request_id":"during-check","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertIn("check c380c32b is running on this task",result["warning"])

    def test_edit_autocreates_from_known_exact_text(self):
        result=self.call("file_edit", {"task_id":"auto-edit-01","path":"docs/example.md",
            "old_text":"beta", "new_text":"edited", "request_id":"auto-request-01"})
        self.assertTrue(result["task_created"])
        self.assertEqual(self.read("auto-edit-01")["lines"],["alpha","edited","gamma"])

    def test_stale_digest_and_missing_digest_are_rejected(self):
        read=self.read();self.edit(read)
        with self.assertRaisesRegex(ValueError,"stale task"):
            self.edit(read,request="different-request")
        # A whole-file replace of an existing draft file needs the digest; a new path does not (#149).
        with self.assertRaisesRegex(ValueError,"needs expected_inputs_sha256"):
            self.call("file_write", {"task_id":read["task_id"],"path":read["path"],
                "content":"x", "request_id":"missing-digest"})

    def test_exact_retry_returns_receipt_and_changed_retry_is_rejected(self):
        read=self.read();first=self.edit(read);again=self.edit(read)
        self.assertEqual(first,again)
        with self.assertRaisesRegex(ValueError,"reused"):
            self.edit(read,new_text="different")
        receipt=self.call("build_work", {"action":"receipt","task_id":read["task_id"],"request_id":"task-edit-01"})
        self.assertEqual(receipt["status"],"success")

    def test_paths_binary_and_symlink_are_rejected(self):
        for path in ["data/user_data/admin/admin.db","data/agent_data/shared_default/shared_default.db",
                     "data/encryption.key","../outside","/code/src/main.rs"]:
            with self.assertRaises(ValueError):
                self.call("file_write", {"task_id":"invalid-path-01","path":path,"content":"x","request_id":"invalid-request"})
        self.assertEqual(self.broker.work,{})
        read=self.read();item=next(iter(self.broker.work.values()))
        folder=Path(item["workspace_path"])
        (folder/"docs/link.md").symlink_to(folder/"docs/example.md")
        with self.assertRaisesRegex(ValueError,"symlink"):
            self.call("file_write", {"task_id":read["task_id"],"path":"docs/link.md","content":"x","request_id":"symlink-request",
                "expected_inputs_sha256":read["workspace_inputs_sha256"]})

    def test_abandoned_and_closed_tasks_do_not_reopen(self):
        self.read();self.call("build_work", {"action":"abandon","task_id":"task-files-01"})
        with self.assertRaisesRegex(ValueError,"no longer open"):
            self.read()
        self.assertEqual(len(self.broker.work),1)
        next(iter(self.broker.work.values()))["status"]="closed"
        with self.assertRaisesRegex(ValueError,"no longer open"):
            self.read()

    def test_closed_task_after_failed_release_names_the_reopen_action(self):
        read=self.read();item=next(iter(self.broker.work.values()));item["status"]="closed"
        self.broker.scheduler.failed_release=lambda work:work is item
        with self.assertRaisesRegex(ValueError,"Reopen it with build_work action=reopen"):
            self.edit(read)
        self.broker.scheduler.failed_release=lambda work:False
        with self.assertRaisesRegex(ValueError,"task is no longer open; use a new Broker ID"):
            self.read()
        # While its release runs the task reads as releasing, not as a closed task to replace.
        item["job_id"]="releasing-job";self.broker.jobs["releasing-job"]={"job_id":"releasing-job","status":"running","phase":"building_api"}
        with self.assertRaisesRegex(ValueError,"task is releasing \\(job releasing-job, building_api\\)"):
            self.read()

    def test_cargo_helper_refuses_only_new_unpinned_crates(self):
        lock='[[package]]\nname = "ring"\nversion = "0.17.0"\n'
        helper=fixtures.host.new_cargo_crates
        self.assertEqual(helper("", '[dependencies]\nserde = "1"\n', lock), ["serde"])
        self.assertEqual(helper("", '[dev-dependencies]\nsha2 = "0.10"\n', lock), ["sha2"])
        self.assertEqual(helper("", '[dependencies]\nring = "0.17"\n', lock), [])
        self.assertEqual(helper("", '[dependencies]\ncore = { path = "../core" }\n', lock), [])
        self.assertEqual(helper("", '[dependencies.tokio]\nversion = "1"\n', lock), ["tokio"])
        self.assertEqual(helper("", '[dependencies.local]\npath = "crates/local"\n', lock), [])
        self.assertEqual(helper('[dependencies]\nserde = "1"\n', '[dependencies]\nserde = "1"\nlog = "0.4"\n', lock), ["log"])
        self.assertEqual(helper("", '[package]\nname = "app"\nserde = "1"\n', lock), [])

    def test_new_crate_in_a_cargo_manifest_is_refused_but_other_files_are_not(self):
        with self.assertRaisesRegex(ValueError,"Adding crate serde needs an online dependency refresh"):
            self.call("file_write", {"task_id":"cargo-task-01","path":"Cargo.toml","content":'[dependencies]\nserde = "1"\n',"request_id":"cargo-request-01"})
        result=self.call("file_write", {"task_id":"cargo-task-02","path":"docs/deps.md","content":'[dependencies]\nserde = "1"\n',"request_id":"cargo-request-02"})
        self.assertEqual(result["status"],"success")

    def test_search_autocreates_and_review_returns_generated_diff(self):
        result=self.call("file_search", {"task_id":"search-task-01","query":"fn main"})
        self.assertTrue(result["task_created"])
        self.assertEqual(result["matches"][0]["path"],"src/sample.rs")
        read=self.read("search-task-01");self.edit(read)
        review=self.call("build_work", {"action":"review","task_id":"search-task-01"})
        self.assertIn("v3/docs/example.md",review["paths"])
        self.assertIn("+changed",review["diff"])
        self.assertEqual(review["workspace_inputs_sha256"],self.read("search-task-01")["workspace_inputs_sha256"])

    def test_review_of_a_long_diff_keeps_the_digest_and_counts(self):
        read=self.read("long-review-01")
        self.call("file_write", {"task_id":"long-review-01","path":"docs/long.md","content":"".join("line %d of a long new doc\n" % n for n in range(900)),
            "request_id":"long-review-write","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        review=self.call("build_work", {"action":"review","task_id":"long-review-01"})
        self.assertEqual(list(review)[0],"expected_inputs_sha256")
        self.assertEqual(review["expected_inputs_sha256"],self.read("long-review-01")["workspace_inputs_sha256"])
        self.assertIn({"path":"v3/docs/long.md","added":900,"removed":0},review["files"])
        self.assertTrue(review["diff_truncated"]);self.assertLess(len(json.dumps(review)),8000)

    def test_a_long_rewrite_echoes_a_short_diff_and_keeps_the_digest(self):
        read=self.read("long-write-01")
        first=self.call("file_write", {"task_id":"long-write-01","path":"docs/long.md","content":"".join("old line %d\n" % n for n in range(400)),
            "request_id":"long-write-a","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        result=self.call("file_write", {"task_id":"long-write-01","path":"docs/long.md","content":"".join("new line %d\n" % n for n in range(400)),
            "request_id":"long-write-b","mode":"replace","expected_inputs_sha256":first["workspace_inputs_sha256"]})
        self.assertTrue(result["diff_truncated"]);self.assertIn("diff cut at 4000",result["diff"])
        self.assertEqual(result["workspace_inputs_sha256"],self.read("long-write-01")["workspace_inputs_sha256"])
        self.assertLess(len(json.dumps(result)),8000)

    def test_search_reads_mjs_and_refuses_an_unsupported_file_type(self):
        self.runner.blob = context(extra={
            "v3/web/shell/shell.browser.test.mjs": "runShell('bubbles');\nrunShell('toolbar');\n",
            "v3/web/shell/misc/notes.bin": "\0bubbles"})
        result = self.call("file_search", {"task_id": "search-mjs-01", "query": "runShell"})
        self.assertEqual({"web/shell/shell.browser.test.mjs"}, {m["path"] for m in result["matches"]})
        self.assertEqual([1, 2], [m["line"] for m in result["matches"]])
        scoped = self.call("file_search", {"task_id": "search-mjs-01", "query": "bubbles",
                                           "path": "web/shell/shell.browser.test.mjs"})
        self.assertEqual([1], [m["line"] for m in scoped["matches"]])
        # A skipped file type must say so; an empty match list would read as "not found".
        with self.assertRaisesRegex(ValueError, "unsupported task search file type: .bin"):
            self.call("file_search", {"task_id": "search-mjs-01", "query": "bubbles",
                                      "path": "web/shell/misc/notes.bin"})
        with self.assertRaisesRegex(ValueError, "no searchable source file"):
            self.call("file_search", {"task_id": "search-mjs-01", "query": "bubbles",
                                      "path": "web/shell/misc"})

    def test_unsupported_argument_refusal_names_it_and_the_alternative(self):
        for name, extra, expected in (
                ("file_search", {"query": "fn", "regex": True, "file_glob": "*.rs", "comments_only": True},
                 "unsupported task file argument for file_search: comments_only. A private-draft file_search "
                 "accepts file_glob, full_lines, limit, path, query, regex, plus broker_id. Only published source takes comments_only: "
                 "omit broker_id to search published source instead."),
                ("file_read", {"path": "docs/example.md", "bogus": 1},
                 "unsupported task file argument for file_read: bogus. A private-draft file_read accepts "
                 "focus, limit, offset, outline, path, plus broker_id.")):
            with self.assertRaises(ValueError) as refused:
                self.call(name, {"task_id": "refusal-task-01", **extra})
            self.assertEqual(str(refused.exception), expected)
            self.assertEqual(fixtures.host.rejection_kind(refused.exception, expected), "unsupported")
        self.assertEqual(self.broker.work, {})
        # A published-only switch left off asks for nothing and is still accepted.
        result = self.call("file_search", {"task_id": "refusal-task-01", "query": "fn main",
                                           "regex": False, "comments_only": False})
        self.assertEqual(result["matches"][0]["path"], "src/sample.rs")

    def test_draft_reads_take_outline_focus_and_pattern(self):
        task = "draft-args-01"
        outline = self.call("file_read", {"task_id": task, "path": "src/sample.rs", "outline": True})
        self.assertEqual(outline["outline"], [{"start": 1, "end": 1, "name": "fn main() {}"}])
        self.call("file_write", {"task_id": task, "path": "docs/head.md", "content": "# A\ntext\n## B\nx\n# C\n",
                                 "request_id": "draft-args-write-01"})
        outline = self.call("file_read", {"task_id": task, "path": "docs/head.md", "outline": True})
        self.assertEqual([(b["start"], b["end"], b["name"]) for b in outline["outline"]],
                         [(1, 4, "# A"), (3, 4, "## B"), (5, 5, "# C")])
        focused = self.call("file_read", {"task_id": task, "path": "docs/head.md", "focus": "the B section"})
        self.assertEqual(focused["scout_source"]["text"], "# A\ntext\n## B\nx\n# C\n")
        self.assertEqual(focused["scout_source"]["blocks"][1], {"start": 3, "end": 4, "name": "## B"})
        self.assertNotIn("scout_source", self.call("file_read", {"task_id": task, "path": "docs/head.md"}))
        with self.assertRaisesRegex(ValueError, "outline or focus, not both"):
            self.call("file_read", {"task_id": task, "path": "docs/head.md", "outline": True, "focus": "the B section"})
        listed = self.call("file_list", {"task_id": task, "pattern": "*.md"})
        paths = [entry["path"] for entry in listed["entries"]]
        self.assertIn("docs/head.md", paths)
        self.assertIn("docs/example.md", paths)
        self.assertNotIn("src/sample.rs", paths)
        self.assertEqual(self.call("file_list", {"task_id": task, "path": "src", "pattern": "sample.rs"})["entries"],
                         [{"name": "sample.rs", "path": "src/sample.rs", "kind": "file"}])
        many = "{head.md,sample.rs,%s}" % ",".join("missing%d.txt" % n for n in range(30))
        paths = [entry["path"] for entry in self.call("file_list", {"task_id": task, "pattern": many})["entries"]]
        self.assertEqual(paths, ["docs/head.md", "src/sample.rs"])
        with self.assertRaisesRegex(ValueError, "more than 64 patterns"):
            self.call("file_list", {"task_id": task, "pattern": "{%s}" % ",".join(map(str, range(65)))})
        with self.assertRaisesRegex(ValueError, "1-1000 character"):
            self.call("file_list", {"task_id": task, "pattern": "x" * 1001})

    def test_draft_read_page_refusal_names_its_bound_and_focus_trims_instead(self):
        task = "draft-bound-01"
        self.call("file_write", {"task_id": task, "path": "docs/wide.md", "content": ("x" * 100 + "\n") * 200,
                                 "request_id": "draft-bound-write-01"})
        with self.assertRaisesRegex(ValueError, "exceeds the 16000-byte page bound"):
            self.call("file_read", {"task_id": task, "path": "docs/wide.md"})
        focused = self.call("file_read", {"task_id": task, "path": "docs/wide.md", "focus": "the last line"})
        self.assertLess(len(focused["lines"]), 200)
        self.assertEqual(focused["total_lines"], 200)
        self.assertEqual(len(focused["scout_source"]["text"]), 101 * 200)

    def test_sessions_do_not_share_tasks(self):
        import uuid
        self.read()
        other=str(uuid.uuid4())
        result=self.call("file_read", {"task_id":"task-files-01","path":"docs/example.md"},
            trusted={**self.trusted,"session_id":other},workspace=other)
        self.assertTrue(result["task_created"])
        self.assertEqual(len(self.broker.work),2)

    def test_file_hash_and_ambiguous_match_are_checked(self):
        read=self.read()
        with self.assertRaisesRegex(ValueError,"changed since inspection; no edit was applied. Its current sha256 is "+read["sha256"]):
            self.edit(read,expected_sha256="0"*64)
        with self.assertRaisesRegex(ValueError,"old_text must match exactly once but matched 3 times; no edit was applied. Add surrounding"):
            self.edit(read,old_text="a\n")
        with self.assertRaisesRegex(ValueError,"matched 0 times; no edit was applied. Reread"):
            self.edit(read,old_text="absent")
        self.assertEqual(self.read()["lines"],["alpha","beta","gamma"])
        self.assertEqual(self.edit(read,expected_sha256=read["sha256"])["status"],"success")

    def test_stale_digest_error_gives_the_digest_that_then_applies(self):
        read=self.read();first=self.edit(read)
        with self.assertRaisesRegex(ValueError,"current expected_inputs_sha256 is "+first["workspace_inputs_sha256"]
                                    +"; no change was applied.*one at a time"):
            self.edit(read,request="second-write-01",old_text="gamma",new_text="third")
        self.assertEqual(self.edit(first | {"path":read["path"]},request="second-write-02",
                                   old_text="gamma",new_text="third")["status"],"success")

    def test_missing_paths_are_named_with_the_nearest_folder(self):
        self.read()
        with self.assertRaisesRegex(ValueError,"source file does not exist: docs/permission/absent.md") as raised:
            self.read(path="docs/permission/absent.md")
        self.assertEqual(host.rejection_kind(raised.exception,str(raised.exception)),"not_found")
        search=lambda path:self.call("file_search",{"task_id":"task-files-01","query":"alpha","path":path})
        with self.assertRaises(ValueError) as raised:
            search("docs/absent/api.rs")
        self.assertEqual(str(raised.exception),
            "[Errno 2] No such file or directory: 'docs/absent/api.rs'. Nearest existing folder 'docs' contains: example.md")
        self.assertEqual(host.rejection_kind(raised.exception,str(raised.exception)),"not_found")
        with self.assertRaisesRegex(ValueError,"Nearest existing folder '.' contains: .*docs/, src/"):
            search("absent")
        self.assertEqual([m["path"] for m in search("docs")["matches"]],["docs/example.md"])


    def test_edits_apply_several_blocks_at_once_or_none(self):
        read=self.read()
        result=self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],
            "edits":[{"old_text":"gamma","new_text":"third"},{"old_text":"alpha","new_text":"first"}],
            "request_id":"multi-edit-01","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertEqual(result["status"],"success")
        self.assertEqual(self.read()["lines"],["first","beta","third"])
        read=self.read()
        for number,(edits,error) in enumerate((
                ([{"old_text":"first","new_text":"x"},{"old_text":"missing","new_text":"y"}],"edits\\[2\\].old_text must match exactly once"),
                ([{"old_text":"first\nbeta","new_text":"x"},{"old_text":"beta","new_text":"y"}],"overlap"),
                ([],"1 to 20"),
                ([{"old_text":"first","new_text":"x","path":"other"}],"each edit takes old_text and new_text, or start_line"))):
            with self.assertRaisesRegex(ValueError,error):
                self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],"edits":edits,
                    "request_id":"multi-bad-"+str(number),
                    "expected_inputs_sha256":read["workspace_inputs_sha256"]})
        with self.assertRaisesRegex(ValueError,"not both"):
            self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],"old_text":"first",
                "new_text":"x","edits":[{"old_text":"beta","new_text":"y"}],
                "request_id":"multi-bad-both","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertEqual(self.read()["lines"],["first","beta","third"])

    def edit_by(self, read, request, **edit):
        return self.call("file_edit", {"task_id":read["task_id"],"path":read["path"],"request_id":request,
            "expected_inputs_sha256":read["workspace_inputs_sha256"], **edit})

    def test_line_range_edit_needs_the_read_hash(self):
        read=self.read()
        with self.assertRaisesRegex(ValueError,"line-range edit needs expected_sha256"):
            self.edit_by(read,"line-edit-00",start_line=2,end_line=2,new_text="second")
        with self.assertRaisesRegex(ValueError,"end_line <= 3"):
            self.edit_by(read,"line-edit-01",start_line=2,end_line=4,new_text="x",expected_sha256=read["sha256"])
        result=self.edit_by(read,"line-edit-02",start_line=2,end_line=2,new_text="second",
                            expected_sha256=read["sha256"])
        self.assertEqual(result["status"],"success")
        self.assertEqual(self.read()["lines"],["alpha","second","gamma"])
        read=self.read()
        self.edit_by(read,"line-edit-03",expected_sha256=read["sha256"],
            edits=[{"start_line":1,"end_line":1,"new_text":""},{"old_text":"gamma","new_text":"third"}])
        self.assertEqual(self.read()["lines"],["second","third"])

    def test_over_escaped_and_reindented_old_text_still_match_once(self):
        read=self.read()
        self.edit_by(read,"escape-write-01",old_text="beta",new_text='call("{\\"id\\":\\"web\\"}")')
        read=self.read()
        over='call("{\\\\\\"id\\\\\\":\\\\\\"web\\\\\\"}")'
        result=self.edit_by(read,"escape-edit-01",old_text=over,new_text=over.replace("web","app"))
        self.assertIn("one level of backslash escaping",result["edit_notes"][0])
        self.assertEqual(self.read()["lines"][1],'call("{\\"id\\":\\"app\\"}")')
        read=self.read()
        result=self.edit_by(read,"loose-edit-01",old_text="  alpha \n"+self.read()["lines"][1]+"   ",new_text="first")
        self.assertIn("leading and trailing spaces",result["edit_notes"][0])
        self.assertEqual(self.read()["lines"][:2],["first","gamma"])

    def test_zero_match_names_the_closest_line_and_the_line_range_option(self):
        read=self.read()
        with self.assertRaisesRegex(ValueError,"matched 0 times.*Closest is line 3: gamma.*start_line and end_line"):
            self.edit_by(read,"closest-edit-01",old_text="gamma ray",new_text="x")

    def test_empty_file_and_noop_write(self):
        result=self.call("file_write", {"task_id":"empty-task-01","path":"docs/empty.md","content":"","request_id":"empty-request-01"})
        self.assertEqual(result["status"],"success")
        read=self.read("empty-task-01","docs/empty.md")
        self.assertEqual(read["lines"],[])
        result=self.call("file_write", {"task_id":read["task_id"],"path":read["path"],"content":"",
            "request_id":"empty-request-02","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertTrue(result["unchanged"])

    def test_write_delete_removes_task_files_including_empty_ones(self):
        read=self.read()
        result=self.call("file_write", {"task_id":read["task_id"],"path":read["path"],"delete":True,"content":None,
            "request_id":"delete-request-01","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        self.assertEqual(result["status"],"success")
        self.assertIn("deleted docs/example.md (3 lines)",result["diff"])
        folder=Path(next(iter(self.broker.work.values()))["workspace_path"])
        self.assertFalse((folder/"docs/example.md").exists())
        empty=self.call("file_write", {"task_id":read["task_id"],"path":"docs/empty.md","content":"",
            "request_id":"delete-request-02","expected_inputs_sha256":result["workspace_inputs_sha256"]})
        self.call("file_write", {"task_id":read["task_id"],"path":"docs/empty.md","delete":True,
            "request_id":"delete-request-03","expected_inputs_sha256":empty["workspace_inputs_sha256"]})
        self.assertFalse((folder/"docs/empty.md").exists())
        review=self.call("build_work", {"action":"review","task_id":read["task_id"]})
        self.assertIn("diff --git a/v3/docs/example.md b/v3/docs/example.md\ndeleted file mode 100644\n",review["diff"])
        current=self.read(read["task_id"],"src/sample.rs")["workspace_inputs_sha256"]
        written=self.call("file_write", {"task_id":read["task_id"],"path":"src/sample.rs","content":"fn main() {}\n// kept\n",
            "delete":None,"request_id":"delete-null-01","expected_inputs_sha256":current})
        self.assertEqual(written["status"],"success")
        current=written["workspace_inputs_sha256"]
        for bad in ({"delete":True,"content":"x"},{"delete":False},{"delete":"yes"}):
            with self.assertRaisesRegex(ValueError,"delete"):
                self.call("file_write", {"task_id":read["task_id"],"path":"src/sample.rs","request_id":"delete-bad-01",
                    "expected_inputs_sha256":current,**bad})
        with self.assertRaisesRegex(ValueError,"existing task file"):
            self.call("file_write", {"task_id":read["task_id"],"path":"docs/missing.md","delete":True,
                "request_id":"delete-bad-02","expected_inputs_sha256":current})

    def test_delete_of_a_changed_file_restores_live_text_and_index_is_refused(self):
        read=self.read()
        folder=Path(next(iter(self.broker.work.values()))["workspace_path"])
        live=(folder/"docs/example.md").read_bytes()
        changed=self.call("file_write", {"task_id":read["task_id"],"path":read["path"],"content":"draft change\n",
            "request_id":"drop-request-01","expected_inputs_sha256":read["workspace_inputs_sha256"]})
        dropped=self.call("file_write", {"task_id":read["task_id"],"path":read["path"],"delete":True,
            "request_id":"drop-request-02","expected_inputs_sha256":changed["workspace_inputs_sha256"]})
        self.assertEqual(dropped["status"],"success")
        self.assertEqual((folder/"docs/example.md").read_bytes(),live)
        self.assertNotIn("deleted file mode",dropped.get("diff",""))
        with self.assertRaisesRegex(ValueError,"never part of a draft"):
            self.call("file_write", {"task_id":read["task_id"],"path":"docs/index.md","content":"x\n",
                "request_id":"drop-request-03","expected_inputs_sha256":dropped["workspace_inputs_sha256"]})

    def test_binary_text_guard_and_wrong_task_id(self):
        self.read();item=next(iter(self.broker.work.values()))
        folder=Path(item["workspace_path"])
        (folder/"docs/binary.md").write_bytes(b"binary\0content")
        with self.assertRaisesRegex(ValueError,"docs/binary.md is binary"):
            self.read(path="docs/binary.md")
        with self.assertRaisesRegex(ValueError,"task_id"):
            self.read(task="bad")

if __name__ == "__main__": unittest.main()
