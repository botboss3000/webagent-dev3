"""Queued source applies: a grant moves a waiting patch onto current source when it still fits.

The broker stores a blocked apply's patch on the waiting task, dry-runs it after each release and
notes the task on the blocker board when it stops fitting. At the grant it applies the patch to the
refreshed tree only on a clean context match, else refuses with the claims held and the paths named.
"""
import difflib,subprocess,time,unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures
import test_scheduler_broker as base


class WaitNoteTests(unittest.TestCase):
    def test_the_wait_note_names_only_the_claims_that_block(self):
        """12-20 root-split-2: advisory claims (module:general, path:*) were listed as if they blocked."""
        import types
        posted=[]
        board=types.SimpleNamespace(notes=lambda *a,**k:{"notes":[]},call=posted.append)
        fake=types.SimpleNamespace(WAIT_NOTE=fixtures.host.scheduler_module.Scheduler.WAIT_NOTE,board=board,
                                   session=lambda key:"S",author=lambda item:"a")
        wanted=["module:general","module:workspace","path:Cargo.toml","path:build.rs"]
        blocker={"label":"root-split-1","scopes":["module:general","module:workspace","path:Cargo.toml","path:build.rs"]}
        fixtures.host.scheduler_module.Scheduler.announce_wait(fake,{"task_id":"root-split-2","key":"k"},[blocker],wanted)
        self.assertIn("is queued behind this task for module:workspace.",posted[0]["text"])

SHARED="".join(f"line {i}\n" for i in range(1,41))

def edited(text,number,value):
    lines=text.splitlines(True);lines[number-1]=value+"\n";return "".join(lines)

def diff(path,before,after,new=False,mode=None):
    """A Git-style unified diff with three context lines, as a session sends it."""
    head=f"diff --git a/{path} b/{path}\n"+("new file mode 100644\n"if new else"")+(f"old mode 100644\nnew mode {mode}\n"if mode else"")
    return head+"".join(difflib.unified_diff(before.splitlines(True),after.splitlines(True),"/dev/null"if new else"a/"+path,"b/"+path))

class QueueRebaseTests(unittest.TestCase):
    tearDown=base.SchedulerBrokerTests.tearDown
    def setUp(self):
        # These fixtures contest docs/shared.md as an ordinary claimed file; docs normally never claim.
        held=patch.object(fixtures.host.scheduler_module.ownership,"mergeable_doc",lambda path:False)
        held.start();self.addCleanup(held.stop)
        base.SchedulerBrokerTests.setUp(self)
    call=base.SchedulerBrokerTests.call;begin=base.SchedulerBrokerTests.begin
    write=base.SchedulerBrokerTests.write;board=base.SchedulerBrokerTests.board
    def prepare(self):
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/shared.md":SHARED})
    def tree(self,item):return Path(item["workspace_path"]).parent
    def digest(self,item):return self.broker.scheduler_digest(self.broker.scheduler_task_snapshot(self.tree(item)))
    def read(self,item,path):return (self.tree(item)/"v3"/path).read_text()
    def apply(self,item,text,request,expected=None):
        return self.call("v3_source_apply",{"task_id":item["task_id"],"request_id":request,"patch":text,
            "expected_inputs_sha256":expected or self.digest(item)})
    def queued(self,item,text,request):
        """Apply while another task holds the file: the request queues and stores its patch."""
        expected=self.digest(item)
        with self.assertRaises(fixtures.host.scheduler_module.Conflict)as blocked:self.apply(item,text,request,expected)
        self.assertEqual(blocked.exception.details["queued_patch"]["request_id"],request)
        return expected,blocked.exception.details
    def release(self,first,free=True):
        """first's tree becomes the published source; free drops its claims as a completed release does."""
        self.runner.blob=self.broker.scheduler_task_snapshot(self.tree(first))
        if free:
            first["status"]="abandoned";self.broker.scheduler.store.retire(first["key"],"Fixture release",abandon=True)
    def claims(self,item):return self.broker.scheduler.store.get(item["key"])["scopes"]

    def test_unchanged_base_applies_without_rebase(self):
        self.prepare();first=self.begin("rb-first-a");waiter=self.begin("rb-waiter-a")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        expected,_=self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-a")
        first["status"]="abandoned";self.broker.scheduler.store.retire(first["key"],"Dropped unreleased",abandon=True)
        result=self.apply(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-a",expected)
        self.assertEqual(result["status"],"success");self.assertNotIn("rebased",result)
        self.assertNotIn("queued_patch",waiter)

    def test_unrelated_hunk_is_rebased_and_receipted(self):
        self.prepare();first=self.begin("rb-first-b");waiter=self.begin("rb-waiter-b")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        text=diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter"))
        expected,_=self.queued(waiter,text,"rb-wait-b")
        # The same request replayed before the grant queues again without a receipt.
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.apply(waiter,text,"rb-wait-b",expected)
        self.assertNotIn("rb-wait-b",waiter.get("applies",{}))
        self.release(first)
        live=self.root/"live";(live/"docs").mkdir(parents=True);(live/"docs/shared.md").write_text(edited(SHARED,2,"first"))
        def git(*args):subprocess.run(["git","-C",str(live),*args],capture_output=True,check=True)
        git("init","-q");git("config","user.email","fixture@example.invalid");git("config","user.name","Fixture")
        git("add","docs/shared.md");git("commit","-qm","Upstream fixture change")
        self.runner.source=live
        result=self.apply(waiter,text,"rb-wait-b",expected)
        self.assertEqual([c.split(" ",1)[1]for c in result["base_commits"]],["Upstream fixture change"])
        self.assertEqual((result["status"],result["rebased"],result["base_changed_paths"]),("success",True,["docs/shared.md"]))
        self.assertIn("different base",result["check_evidence"])
        self.assertEqual(self.read(waiter,"docs/shared.md"),edited(edited(SHARED,2,"first"),30,"waiter"))
        self.assertIn("path:docs/shared.md",self.claims(waiter))
        # The same request after the grant returns the first receipt.
        self.assertEqual(self.apply(waiter,text,"rb-wait-b",expected),result)
        self.assertEqual(waiter["rebased"]["request_id"],"rb-wait-b")
        # A second apply on the rebased task is judged against the current digest only.
        second=diff("docs/shared.md",self.read(waiter,"docs/shared.md"),edited(self.read(waiter,"docs/shared.md"),35,"again"))
        with self.assertRaisesRegex(ValueError,"stale source inputs"):self.apply(waiter,second,"rb-second-b",expected)
        self.assertEqual(self.apply(waiter,second,"rb-second-b")["status"],"success")
        self.assertNotIn("rebased",waiter["applies"]["rb-second-b"])

    def test_same_hunk_is_refused_with_paths_named_and_claims_held(self):
        self.prepare();first=self.begin("rb-first-c");waiter=self.begin("rb-waiter-c")
        self.write(first,"docs/shared.md",edited(SHARED,30,"first"))
        expected,_=self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-c")
        self.release(first)
        with self.assertRaisesRegex(ValueError,r"Queued task refreshed to current source; the patch no longer fits: docs/shared.md \(changed upstream"):
            self.apply(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-c",expected)
        self.assertIn("path:docs/shared.md",self.claims(waiter))
        self.assertEqual(self.read(waiter,"docs/shared.md"),edited(SHARED,30,"first"))
        self.assertNotIn("queued_patch",waiter)
        # The refused request is not receipted; replaying its old digest is now stale.
        with self.assertRaisesRegex(ValueError,"stale source inputs"):
            self.apply(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-c",expected)
        current=self.read(waiter,"docs/shared.md")
        fixed=self.apply(waiter,diff("docs/shared.md",current,edited(current,30,"both")),"rb-fixed-c")
        self.assertEqual(fixed["status"],"success");self.assertNotIn("rebased",fixed)

    def test_claims_kept_after_a_refusal_stay_when_the_heartbeat_lapses(self):
        """No timer frees refused claims; the owner or an administrator takes over or abandons."""
        self.prepare();first=self.begin("rb-first-d");waiter=self.begin("rb-waiter-d")
        self.write(first,"docs/shared.md",edited(SHARED,30,"first"))
        expected,_=self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-d")
        self.release(first)
        with self.assertRaisesRegex(ValueError,"no longer fits"):
            self.apply(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-d",expected)
        scheduler=self.broker.scheduler;self.assertTrue(self.claims(waiter))
        kept=self.claims(waiter);later=time.time()+86400
        with patch.object(scheduler.store,"clock",lambda:later):
            scheduler.housekeeping();scheduler.housekeeping()
        self.assertEqual(self.claims(waiter),kept)

    def test_refuses_rather_than_guesses(self):
        cases={
            "deleted":(lambda f:self.call("file_write",{"task_id":f["task_id"],"path":"docs/shared.md","delete":True,
                        "expected_inputs_sha256":self.digest(f),"request_id":"rb-delete-up"}),
                       lambda:diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"deleted or renamed upstream"),
            "exists":(lambda f:self.write(f,"docs/new.md","theirs\n"),
                      lambda:diff("docs/new.md","","mine\n",new=True),"added upstream"),
            "mode":(lambda f:self.write(f,"docs/shared.md",edited(SHARED,2,"first")),
                    lambda:diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter"),mode="100755"),"the patch changes the file mode"),
            "mixed":(lambda f:self.write(f,"docs/shared.md",edited(SHARED,2,"first")),
                     lambda:diff("build-service/fixture_tool.py","","x = 1\n",new=True)+diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),
                     "build-service/ mixed with other files"),
        }
        for name,(upstream,make,reason)in cases.items():
            with self.subTest(name):
                self.prepare();first=self.begin("rb-first-"+name);waiter=self.begin("rb-waiter-"+name)
                upstream(first)
                expected,_=self.queued(waiter,make(),"rb-wait-"+name)
                self.release(first)
                with self.assertRaisesRegex(ValueError,"no longer fits: .*"+reason):
                    self.apply(waiter,make(),"rb-wait-"+name,expected)
                self.assertTrue(self.claims(waiter))
                waiter["status"]="abandoned";self.broker.scheduler.store.retire(waiter["key"],"Fixture done",abandon=True)

    def test_a_mode_only_difference_is_not_a_base_change(self):
        """Archives and trees keep modes inconsistently (0o700 vs 0o775): only bytes decide."""
        source=Path(self.root/"fit");(source/"docs").mkdir(parents=True);(source/"docs/shared.md").write_text(SHARED)
        text=diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter"))
        digest=fixtures.host.hashlib.sha256(SHARED.encode()).hexdigest()
        changed,reasons=fixtures.host.queued_patch_fit(source,text,["docs/shared.md"],
            {"docs/shared.md":[0o775,digest]},{"docs/shared.md":[0o700,digest]})
        self.assertEqual((changed,reasons),([],{}))

    def test_a_patch_already_in_the_refreshed_file_says_so(self):
        source=Path(self.root/"fit-done");(source/"docs").mkdir(parents=True)
        done=edited(SHARED,30,"waiter");(source/"docs/shared.md").write_text(done)
        text=diff("docs/shared.md",SHARED,done)
        sha=lambda s:fixtures.host.hashlib.sha256(s.encode()).hexdigest()
        changed,reasons=fixtures.host.queued_patch_fit(source,text,["docs/shared.md"],
            {"docs/shared.md":[0o644,sha(SHARED)]},{"docs/shared.md":[0o644,sha(done)]})
        self.assertEqual(changed,["docs/shared.md"])
        self.assertIn("already contains this patch's change",reasons["docs/shared.md"])

    def test_prepared_path_is_rebased_too(self):
        self.prepare();first=self.begin("rb-first-p");waiter=self.begin("rb-waiter-p")
        self.write(first,"docs/fresh.md","first\n");self.write(first,"README.md","released\n")
        tree=self.tree(first);(tree/"v3/docs/fresh.md").unlink()  # first holds the claim but publishes only README.md
        expected=self.digest(waiter)
        prepared=self.call("v3_source_prepare",{"task_id":waiter["task_id"],"files":[{"path":"docs/fresh.md","content":"mine\n"}],
            "expected_inputs_sha256":expected})
        args={"task_id":waiter["task_id"],"request_id":"rb-prepared","prepared_id":prepared["prepared_id"],"expected_inputs_sha256":expected}
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.call("v3_source_apply_prepared",args)
        self.release(first)
        result=self.call("v3_source_apply_prepared",args)
        self.assertEqual((result["status"],result["rebased"],result["base_changed_paths"]),("success",True,[]))
        self.assertEqual((self.read(waiter,"docs/fresh.md"),self.read(waiter,"README.md")),("mine\n","released\n"))

    def test_stored_request_alone_may_use_its_pre_refresh_digest_once(self):
        """Another call took the grant: only the exact stored request applies with the old digest."""
        self.prepare();first=self.begin("rb-first-s");waiter=self.begin("rb-waiter-s")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        text=diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter"))
        expected,_=self.queued(waiter,text,"rb-wait-s")
        self.release(first)
        value=self.broker.scheduler.store.get(waiter["key"])
        granted=self.call("build_work",{"action":"reserve","task_id":waiter["task_id"],"paths":["docs/shared.md"],
            "request_id":"rb-reserve-s","expected_revision":value["revision"],"expected_epoch":value["epoch"]})
        self.assertTrue(granted["acquired"])
        other=diff("docs/shared.md",SHARED,edited(SHARED,31,"other"))
        with self.assertRaisesRegex(ValueError,"stale source inputs"):self.apply(waiter,other,"rb-other-s",expected)
        result=self.apply(waiter,text,"rb-wait-s",expected)
        self.assertEqual((result["status"],result["rebased"]),("success",True))
        self.assertNotIn("queued_patch",waiter)
        with self.assertRaisesRegex(ValueError,"stale source inputs"):self.apply(waiter,other,"rb-other2-s",expected)

    def test_finish_names_a_queued_patch_before_closing_the_task(self):
        """A queued edit is never dropped in silence: finish names its request and paths and keeps it on the record."""
        self.prepare();first=self.begin("rb-first-finish");waiter=self.begin("rb-waiter-finish")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        self.write(waiter,"docs/own.md","mine\n")
        expected,_=self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-finish-q")
        reply=self.call("build_work",{"action":"finish","task_id":waiter["task_id"],
            "expected_inputs_sha256":expected})
        self.assertEqual(reply["status"],"closed",reply)
        self.assertEqual(reply["queued_patch"]["request_id"],"rb-finish-q")
        self.assertEqual(reply["queued_patch"]["paths"],["docs/shared.md"])
        self.assertIn("not applied",reply["queued_patch"]["warning"])
        self.assertEqual(waiter["dropped_queued_patch"]["request_id"],"rb-finish-q")

    def test_a_file_the_task_edited_earlier_does_not_look_broken_after_a_release(self):
        """12-20 root-split-1 apply-4: the dry run used the published file, which lacks the task's own earlier edits,
        so every release posted a false "no longer fits" note. It now checks the draft moved onto the release."""
        # build.rs keeps the exclusive module:workspace claim, so the waiter really queues behind first.
        self.runner.blob=fixtures.context(extra={"v3/README.md":"original\n","v3/docs/shared.md":SHARED,"v3/build.rs":SHARED})
        self.board()
        first=self.begin("rb-first-e");waiter=self.begin("rb-waiter-e")
        own="".join(f"own {i}\n" for i in range(1,21))
        self.write(waiter,"docs/own.md",own)
        self.write(first,"build.rs",edited(SHARED,2,"first"))
        text=diff("docs/own.md",own,edited(own,10,"own again"))+diff("build.rs",SHARED,edited(SHARED,30,"waiter"))
        self.queued(waiter,text,"rb-wait-e")
        self.release(first,free=False);self.broker.queued_patch_fits()
        fit=waiter["queued_patch"]["fit"]
        self.assertTrue(fit["fits"],fit)
        notes=[n for n in self.broker.scheduler.board.notes("rb-waiter-e")["notes"]if not n["text"].startswith("Automatic: task ")]
        self.assertEqual(notes,[])

    def test_a_queued_patch_another_release_shipped_is_noted_as_published(self):
        self.prepare();self.board()
        first=self.begin("rb-first-p");waiter=self.begin("rb-waiter-p")
        same=edited(SHARED,30,"same change")
        self.write(first,"docs/shared.md",same)
        self.queued(waiter,diff("docs/shared.md",SHARED,same),"rb-wait-p")
        self.release(first,free=False);self.broker.queued_patch_fits()
        fit=waiter["queued_patch"]["fit"]
        self.assertEqual((fit["fits"],fit.get("already_published")),(False,True))
        notes=[n["text"]for n in self.broker.scheduler.board.notes("rb-waiter-p")["notes"]if not n["text"].startswith("Automatic: task ")]
        self.assertEqual(len(notes),1);self.assertIn("already contains your queued patch",notes[0]);self.assertNotIn("no longer fits",notes[0])

    def test_a_new_file_write_echoes_only_its_first_lines(self):
        self.prepare();item=self.begin("rb-newfile-w")
        result=self.call("file_write",{"task_id":item["task_id"],"path":"docs/long.md","content":"".join(f"row {i}\n"for i in range(150)),
            "request_id":"rb-newfile-req","expected_inputs_sha256":self.digest(item)})
        self.assertIn("new file, 150 lines in all",result["diff"]);self.assertNotIn("row 120",result["diff"])
        self.assertEqual(list(result)[:2],["status","workspace_inputs_sha256"])

    def test_dry_run_after_release_notes_the_waiter_and_a_replacement_keeps_its_place(self):
        self.prepare();self.board()
        first=self.begin("rb-first-n");waiter=self.begin("rb-waiter-n");later=self.begin("rb-later-n")
        self.write(first,"docs/shared.md",edited(SHARED,30,"first"))
        expected,details=self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-n")
        self.assertTrue(details["queued_patch"]["fit"]["fits"])
        self.queued(later,diff("docs/shared.md",SHARED,edited(SHARED,5,"later")),"rb-later-n")
        # first's release is published but it still holds its claims (commit pending).
        self.release(first,free=False);self.broker.queued_patch_fits()
        fit=waiter["queued_patch"]["fit"]
        self.assertEqual((fit["fits"],sorted(fit["reasons"])),(False,["docs/shared.md"]))
        self.assertTrue(later["queued_patch"]["fit"]["fits"])
        notes=self.broker.scheduler.board.notes("rb-waiter-n")["notes"];notes=[n for n in notes if not n["text"].startswith("Automatic: task ")]
        self.assertEqual(len(notes),1);self.assertIn("docs/shared.md",notes[0]["text"]);self.assertIn("keeps your place",notes[0]["text"])
        self.assertEqual(self.broker.scheduler.board.notes("rb-later-n")["notes"],[])
        self.broker.queued_patch_fits()  # Once per release: no second note.
        self.assertEqual(len([n for n in self.broker.scheduler.board.notes("rb-waiter-n")["notes"]if not n["text"].startswith("Automatic: task ")]),1)
        # Releasing task's preflight names the waiting tasks it will move.
        published=edited(SHARED,30,"first")
        replacement=diff("docs/shared.md",published,edited(published,30,"first and waiter"))
        created=self.broker.scheduler.store.get(waiter["key"])["created"]
        _,details=self.queued(waiter,replacement,"rb-replace-n")
        self.assertTrue(details["queued_patch"]["fit"]["fits"])
        self.assertEqual(self.broker.scheduler.store.get(waiter["key"])["created"],created)
        self.assertEqual(waiter["queued_patch"]["request_id"],"rb-replace-n")
        first["status"]="abandoned";self.broker.scheduler.store.retire(first["key"],"Fixture release",abandon=True)
        # The waiter is ahead of later in the queue: later still waits behind it.
        with self.assertRaises(fixtures.host.scheduler_module.Conflict):self.apply(later,diff("docs/shared.md",SHARED,edited(SHARED,5,"later")),"rb-later-n")
        result=self.apply(waiter,replacement,"rb-replace-n",expected)
        self.assertEqual((result["status"],result["rebased"],result["base_changed_paths"]),("success",True,[]))
        self.assertEqual(self.read(waiter,"docs/shared.md"),edited(SHARED,30,"first and waiter"))

    def test_stale_digest_matching_nothing_is_refused(self):
        self.prepare();first=self.begin("rb-first-x");waiter=self.begin("rb-waiter-x")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        text=diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter"))
        self.queued(waiter,text,"rb-wait-x")
        self.release(first)
        with self.assertRaisesRegex(ValueError,"stale source inputs"):self.apply(waiter,text,"rb-wait-x","0"*64)

    def test_preflight_lists_waiting_tasks_this_release_moves(self):
        self.prepare();first=self.begin("rb-first-w");waiter=self.begin("rb-waiter-w")
        self.write(first,"docs/shared.md",edited(SHARED,2,"first"))
        self.queued(waiter,diff("docs/shared.md",SHARED,edited(SHARED,30,"waiter")),"rb-wait-w")
        report=self.call("build_work",{"action":"preflight","task_id":first["task_id"]})
        self.assertEqual([(w["task_id"],w["paths"])for w in report["waiting_overlaps"]],[("rb-waiter-w",["docs/shared.md"])])

if __name__=="__main__":unittest.main()
