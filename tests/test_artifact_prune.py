"""Artifact pruner: defers while a build is in a release step, may overlap compile/test steps, never crashes on job records."""
import importlib.util,json,os,tempfile,unittest,unittest.mock
from pathlib import Path
SPEC=importlib.util.spec_from_file_location("artifact_prune",Path(__file__).parents[1]/"build-service/artifact_prune.py")
prune=importlib.util.module_from_spec(SPEC);SPEC.loader.exec_module(prune)
class BuildBusyTests(unittest.TestCase):
    def busy(self,**job):
        with tempfile.TemporaryDirectory()as root:
            (Path(root)/"0845a771-30b4-4e94-9149-ec723040144f.json").write_text(json.dumps(job))
            return prune.build_busy(prune.JobRecords(Path(root)).refresh())
    def step(self,name):return {"id":"a"*32,"phase":name,"recipe":"r","started_at":1.0}
    def test_active_steps_are_records_and_compile_or_test_steps_may_overlap(self):
        # The 2026-11-27 crash: active_phases holds dicts; set() of them raised TypeError.
        self.assertIsNone(self.busy(status="running",phase="building_api",active_phases=[self.step("compile_test"),self.step("test")]))
        self.assertIsNone(self.busy(status="running",phase="building_api",active_phases=[]))
    def test_release_steps_and_phases_hold_pruning_back(self):
        self.assertEqual(self.busy(status="running",phase="building_api",active_phases=[self.step("compile_release"),self.step("early_rollback_save")]),
                         "build in a release or rollback phase")
        self.assertEqual(self.busy(status="running",phase="recreating"),"build in a release or rollback phase")
        self.assertEqual(self.busy(status="needs_decision"),"decision-waiting build")
        # An entry it cannot read counts as unsafe.
        self.assertEqual(self.busy(status="running",phase="building_api",active_phases=["compile_test"]),"build in a release or rollback phase")
        self.assertIsNone(self.busy(status="completed",phase="finished",active_phases=[self.step("early_rollback_save")]))
class JobRecordsTests(unittest.TestCase):
    def setUp(self):
        folder=tempfile.TemporaryDirectory();self.addCleanup(folder.cleanup);self.root=Path(folder.name)
    def write(self,name,**job):
        """Replaced in one step, as the broker writes its records."""
        path=self.root/(name+".json");path.with_suffix(".new").write_text(json.dumps(job));os.replace(path.with_suffix(".new"),path)
    def test_only_changed_new_or_removed_records_are_read_again(self):
        records=prune.JobRecords(self.root);read=[];real=prune.load
        self.write("a",status="failed",log="long");self.write("b",status="completed")
        with unittest.mock.patch.object(prune,"load",lambda p:read.append(p.stem) or real(p)):
            self.assertEqual(records.refresh(),{"a":{"status":"failed"},"b":{"status":"completed"}});read.clear()
            records.refresh();self.assertEqual(read,[])
            self.write("a",status="queued");self.write("c",status="running");(self.root/"b.json").unlink()
            self.assertEqual(records.refresh(),{"a":{"status":"queued"},"c":{"status":"running"}});self.assertEqual(sorted(read),["a","c"])
    def test_an_unreadable_record_raises_every_time_and_never_falls_back_to_its_old_content(self):
        records=prune.JobRecords(self.root);self.write("a",status="failed");records.refresh()
        for text in ("{","[]"):
            (self.root/"a.json").write_text(text)
            for _ in range(2):
                with self.assertRaises(ValueError):records.refresh()
class RunTests(unittest.TestCase):
    """main() with --apply on real folders: what is deleted follows the records as they are at that moment."""
    def setUp(self):
        folder=tempfile.TemporaryDirectory();self.addCleanup(folder.cleanup);self.root=Path(folder.name)
        (self.root/"coordination").mkdir();(self.root/"coordination/items.json").write_text("{}")
        self.ids=["%08d-30b4-4e94-9149-ec723040144f"%n for n in range(3)]
        for jid in self.ids:self.record(jid,"failed");(self.root/jid).mkdir();os.utime(self.root/jid,(0,0))
    def record(self,jid,status,**extra):
        (self.root/(jid+".json")).write_text(json.dumps({"job_id":jid,"status":status,"finished_at":0,**extra}))
    def run_main(self,sizing=None,**constants):
        healthy=json.dumps([{"State":{"Health":{"Status":"healthy"}},"Mounts":[]}]*3)
        def check_output(cmd,**kw):
            if cmd[0]=="docker":return healthy
            if sizing:sizing(Path(cmd[-1]))
            return "4\t"+cmd[-1]+"\n"
        with unittest.mock.patch.multiple(prune,ROOT=self.root,CONFIG=self.root/"none",**constants),\
             unittest.mock.patch.object(prune.subprocess,"check_output",check_output),\
             unittest.mock.patch("sys.argv",["v3-artifact-prune","--apply"]),unittest.mock.patch("builtins.print") as out:
            prune.main()
        return [jid for jid in self.ids if (self.root/jid).exists()],"\n".join(str(c.args[0]) for c in out.call_args_list)
    def test_all_expired_folders_go_in_one_run(self):
        self.assertEqual(self.run_main()[0],[])
    def test_a_release_retried_during_the_run_keeps_its_folder_and_the_rest_go(self):
        self.assertEqual(self.run_main(lambda p:self.record(self.ids[1],"queued"))[0],[self.ids[1]])
    def test_a_release_step_or_an_unreadable_record_stops_the_run(self):
        for write in (lambda p:self.record("other","running",phase="recreating"),lambda p:(self.root/"other.json").write_text("{")):
            left,out=self.run_main(write);self.assertEqual(left,self.ids);self.assertIn("cleanup stopped",out)
            (self.root/"other.json").unlink()
    def test_the_time_limit_ends_the_run_with_its_report(self):
        left,out=self.run_main(RUN_SECONDS=0)
        self.assertEqual(left,self.ids);self.assertIn("time limit: 3 of 3 left for the next run",out);self.assertIn('"count": 0',out)
    def test_a_folder_too_slow_to_size_is_still_deleted(self):
        def slow(path):raise prune.subprocess.TimeoutExpired("du",30)
        self.assertEqual(self.run_main(slow)[0],[])
        report=json.loads(next((self.root/"operator-pruning").glob("2*.json")).read_text())
        self.assertEqual([a["bytes"] for a in report["artifacts"]],[None]*3)
class CloseoutHoldTests(unittest.TestCase):
    def plan(self,now,task=None,job=None):
        """A completed isolated release finished at t=0 whose files are older than the age grace."""
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);jid="0845a771-30b4-4e94-9149-ec723040144f";key="a"*64
            for path in (root/jid,root/"coordination/trees"/key):path.mkdir(parents=True);os.utime(path,(0,0))
            jobs={jid:{"job_id":jid,"status":"completed","isolated":True,"finished_at":0,**(job or {})},
                  "b"*8:{"job_id":"b"*8,"status":"completed","isolated":True,"finished_at":now},"c"*8:{"job_id":"c"*8,"status":"completed","isolated":True,"finished_at":now}}
            items={key:{"task_id":"docs","status":"closed","job_id":jid,"finished_at":0,**(task or {})}}
            # Real files dated t=0 (12-21: a Path.stat stub carrying only st_mtime broke exists()/is_symlink() under the
            # check container's Python 3.12, whose pathlib reads st_mode through stat()).
            return {p.name for p in prune.plan(root,items,jobs,[],now,grace=86400)},prune.closeout_holds(items,jobs,now,86400)
    def test_a_pending_closeout_keeps_its_release_files_until_the_grace_ends(self):
        kept,held=self.plan(7300)
        self.assertEqual(kept,set());self.assertEqual(list(held.values()),["docs"])
        removed,held=self.plan(86401)
        self.assertEqual(removed,{"0845a771-30b4-4e94-9149-ec723040144f","a"*64});self.assertEqual(held,{})
    def test_released_waived_or_abandoned_closeouts_are_not_held(self):
        for task,job in [({}, {"write_claim_release":{"commit":"d"*40}}),({"closeout_waived":{"by":"broker"}},{}),({"status":"abandoned"},{})]:
            self.assertEqual(self.plan(7300,task,job)[1],{},(task,job))
class CancelledDraftTests(unittest.TestCase):
    """#561: a cancelled release's task can be reopened, so its draft outlives the two-hour grace."""
    def plan(self,now,task_status="closed",cancelled_at=0,**options):
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);jid="0845a771-30b4-4e94-9149-ec723040144f";key="a"*64
            for path in (root/jid,root/"coordination/trees"/key,root/"checks"/key):path.mkdir(parents=True);os.utime(path,(0,0))
            jobs={jid:{"job_id":jid,"status":"cancelled","isolated":True,"finished_at":cancelled_at}}
            items={key:{"task_id":"cancelled","status":task_status,"job_id":jid,"finished_at":0}}
            return {str(p.relative_to(root)) for p in prune.plan(root,items,jobs,[],now,**options)}
    def test_only_the_draft_is_kept_until_the_configured_time_ends(self):
        rest={"0845a771-30b4-4e94-9149-ec723040144f","checks/"+"a"*64};draft="coordination/trees/"+"a"*64
        self.assertEqual(self.plan(7300),rest)
        self.assertEqual(self.plan(604801),rest)  # the stale-task deletion (seven days) still reads it
        self.assertEqual(self.plan(691201),rest|{draft})
        self.assertEqual(self.plan(691201,cancelled_at=3600),rest)  # counted from the cancel
        self.assertEqual(self.plan(8000,draft_keep=7600),rest|{draft})
        self.assertEqual(self.plan(7300,task_status="abandoned"),rest|{draft})
    def test_a_failed_release_folder_goes_after_the_same_time_once_its_task_ended(self):
        jid="0845a771-30b4-4e94-9149-ec723040144f"
        def gone(now,items,**job):
            with tempfile.TemporaryDirectory()as root:
                root=Path(root);(root/jid).mkdir();os.utime(root/jid,(0,0))
                return bool(prune.plan(root,items,{jid:{"job_id":jid,"status":"failed","isolated":True,"finished_at":0,**job}},[],now))
        self.assertFalse(gone(691199,{}));self.assertTrue(gone(691200,{}))
        self.assertTrue(gone(691200,{"a"*64:{"status":"abandoned","job_id":jid}}))
        for status in ("open","closed"):self.assertFalse(gone(10**7,{"a"*64:{"status":status,"job_id":jid}}))
        self.assertFalse(gone(10**7,{"a"*64:{"status":"open","job_id":"newer"}},ownership_id="a"*64))  # an earlier attempt
        for status in ("uncertain","interrupted","running"):self.assertFalse(gone(10**7,{},status=status))
    def test_a_failed_attempt_goes_once_a_later_release_completed_its_task(self):
        jid,last,key="0845a771-30b4-4e94-9149-ec723040144f","1845a771-30b4-4e94-9149-ec723040144f","a"*64;now=10**7
        def gone(task="closed",age=691200,**latest):
            with tempfile.TemporaryDirectory()as root:
                root=Path(root);(root/jid).mkdir();os.utime(root/jid,(0,0))
                jobs={jid:{"job_id":jid,"status":"failed","isolated":True,"finished_at":now-age,"ownership_id":key},
                      last:{"job_id":last,"status":"completed","isolated":True,"finished_at":now-7200,"write_claim_release":{"commit":"d"*40},**latest}}
                return root/jid in prune.plan(root,{key:{"task_id":"t","status":task,"job_id":last}},jobs,[],now)
        self.assertTrue(gone());self.assertFalse(gone(age=691199))
        self.assertFalse(gone(task="open"))
        self.assertFalse(gone(write_claim_release=None))  # its closeout is still pending
        for status in ("failed","cancelled","running","queued","uncertain","interrupted","needs_decision"):self.assertFalse(gone(status=status),status)
    def test_the_pinned_job_never_goes(self):
        jid="0845a771-30b4-4e94-9149-ec723040144f"
        def gone(now,items):
            with tempfile.TemporaryDirectory()as root:
                root=Path(root);(root/jid).mkdir();os.utime(root/jid,(0,0))
                return bool(prune.plan(root,items,{jid:{"job_id":jid,"status":"failed","finished_at":0}},[],now))
        self.assertTrue(gone(10**7,{}))
        with unittest.mock.patch.object(prune,"PIN",jid):self.assertFalse(gone(10**7,{}))
    def test_the_time_comes_from_the_broker_config(self):
        with tempfile.TemporaryDirectory()as root:
            path=Path(root)/"c.json";path.write_text(json.dumps({"scheduler":{"cancelled_draft_keep_seconds":9000}}))
            with unittest.mock.patch.object(prune,"CONFIG",path):self.assertEqual(prune.cancelled_draft_keep(),9000)
            path.write_text("{}")
            with unittest.mock.patch.object(prune,"CONFIG",path):self.assertEqual(prune.cancelled_draft_keep(),691200)
class LateAuditDraftTests(unittest.TestCase):
    """docs/build-audit.md "Late audit": a completed release's draft stays while its late audit waits or runs."""
    def plan(self,now,late):
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);jid="0845a771-30b4-4e94-9149-ec723040144f";key="a"*64
            for path in (root/"coordination/trees"/key,root/"checks"/key):path.mkdir(parents=True);os.utime(path,(0,0))
            jobs={jid:{"job_id":jid,"status":"completed","finished_at":0,"late_audit":late}}
            items={key:{"task_id":"late","status":"closed","job_id":jid,"finished_at":0}}
            return {str(p.relative_to(root)) for p in prune.plan(root,items,jobs,[],now)}
    def test_the_draft_waits_for_its_late_audit_at_most_a_day_and_a_little(self):
        draft,checks="coordination/trees/"+"a"*64,"checks/"+"a"*64
        for late in ("waiting","running"):
            self.assertEqual(self.plan(3*3600,late),{checks},late)
            self.assertEqual(self.plan(27*3600,late),{checks,draft},late)
        for late in ("passed","never",None):
            self.assertEqual(self.plan(3*3600,late),{checks,draft},late)
class MergeFolderTests(unittest.TestCase):
    """#414: an ended task's .remerge/.premerge folders, only with --merge-folders, only when nothing in them is lost."""
    KEY="a"*64
    def setUp(self):
        self.dir=tempfile.TemporaryDirectory();self.addCleanup(self.dir.cleanup);self.root=Path(self.dir.name)
        self.trees=self.root/"coordination/trees";self.trees.mkdir(parents=True)
        # Git holds exactly these contents (patched: no repository in the test).
        known={prune.blob_id(b"in git\n")}
        patcher=unittest.mock.patch.object(prune,"git_known",lambda ids:set(ids)&known);patcher.start();self.addCleanup(patcher.stop)
    def folder(self,suffix,files,age=0):
        path=self.trees/(self.KEY+suffix)
        for name,body in files.items():
            (path/name).parent.mkdir(parents=True,exist_ok=True);(path/name).write_bytes(body)
        for top,dirs,names in os.walk(path):
            for n in dirs+names:os.utime(os.path.join(top,n),(age,age))
        os.utime(path,(age,age));return path
    def plan(self,merge_folders=True,status="abandoned",now=10**6):
        kept=[];items={self.KEY:{"task_id":"release-priority","status":status,"job_id":None,"finished_at":0}}
        out=prune.plan(self.root,items,{},[],now,merge_folders=merge_folders,kept=kept)
        return {p.name for p in out},kept
    def test_generated_or_git_held_files_go_and_an_unknown_file_keeps_the_folder(self):
        self.folder(".premerge",{"v3/build-service/__pycache__/x.cpython-314.pyc":b"\0bytecode"})
        self.folder(".remerge",{"v3/a.py":b"in git\n","v3/tests/test_new.py":b"only here\n"})
        removed,kept=self.plan()
        self.assertEqual(removed,{self.KEY+".premerge"})
        self.assertEqual([k["reason"] for k in kept],["1 file(s) in no Git history, e.g. v3/tests/test_new.py"])
    def test_a_fifo_or_a_non_bytecode_cache_file_keeps_the_folder_without_blocking(self):
        path=self.folder(".remerge",{"v3/__pycache__/notes.txt":b"not bytecode"})
        self.assertEqual([k["reason"] for k in self.plan()[1]],["1 file(s) in no Git history, e.g. v3/__pycache__/notes.txt"])
        (path/"v3/__pycache__/notes.txt").unlink();os.mkfifo(path/"v3/pipe");os.utime(path,(0,0))
        removed,kept=self.plan()
        self.assertEqual(removed,set());self.assertEqual([k["reason"] for k in kept],["contains a special file v3/pipe"])

    def test_off_without_the_flag_young_open_or_linked_folders_stay(self):
        self.folder(".premerge",{"v3/__pycache__/x.pyc":b"x"})
        self.assertEqual(self.plan(merge_folders=False),(set(),[]))          # --apply alone: exactly as before
        self.assertEqual(self.plan(status="open")[0],set())                  # the task has not ended
        self.assertEqual(self.plan(now=prune.AGE-1)[0],set())               # younger than the grace age
        link=self.trees/(self.KEY+".remerge");link.symlink_to(self.root)
        removed,kept=self.plan()
        self.assertNotIn(self.KEY+".remerge",removed)
        self.assertEqual([k["reason"] for k in kept],["a link, mounted or younger than the grace age"])
    def test_a_dry_run_with_merge_folders_deletes_nothing(self):
        path=self.folder(".premerge",{"v3/__pycache__/x.pyc":b"x"})
        jid="0845a771-30b4-4e94-9149-ec723040144f";items={self.KEY:{"task_id":"t","status":"abandoned","job_id":None,"finished_at":0}}
        (self.root/"coordination/items.json").write_text(json.dumps(items))
        healthy=json.dumps([{"State":{"Health":{"Status":"healthy"}},"Mounts":[]}]*3)
        def check_output(cmd,**kw):
            return healthy if cmd[:2]==["docker","inspect"] else "4\t"+str(cmd[-1])+"\n"
        with unittest.mock.patch.object(prune,"ROOT",self.root),unittest.mock.patch.object(prune.subprocess,"check_output",check_output),\
             unittest.mock.patch("sys.argv",["v3-artifact-prune","--merge-folders"]),unittest.mock.patch("builtins.print") as out:
            prune.main()
        self.assertTrue(path.is_dir())
        self.assertIn(unittest.mock.call("would remove "+str(path)),out.call_args_list)
class ReachableBlobTests(unittest.TestCase):
    """#414 review: a blob only in the object store (reachable from no commit) can be removed by gc, so it is not known."""
    def test_only_blobs_reachable_from_a_commit_are_known(self):
        import subprocess
        with tempfile.TemporaryDirectory()as root:
            git=lambda *a,**k:subprocess.run(["git","-C",root,*a],check=True,capture_output=True,text=True,**k).stdout.strip()
            git("init","-q");Path(root,"kept.txt").write_text("in a commit\n");git("add","kept.txt")
            git("-c","user.name=t","-c","user.email=t@example.test","commit","-qm","c")
            loose=Path(root,"loose.txt");loose.write_text("only in the object store\n");git("hash-object","-w",str(loose))
            committed,dangling=prune.file_blob_id(str(Path(root,"kept.txt"))),prune.file_blob_id(str(loose))
            with unittest.mock.patch.object(prune,"CHECKOUT",Path(root)),unittest.mock.patch.object(prune,"_REACHABLE",None):
                self.assertEqual({committed},prune.git_known({committed,dangling}))
    def test_a_failing_git_is_asked_once_per_run(self):
        import subprocess
        calls=[]
        def run(*a,**k):calls.append(a);raise subprocess.TimeoutExpired("git",300)
        with unittest.mock.patch.object(prune.subprocess,"run",run),unittest.mock.patch.object(prune,"_REACHABLE",None):
            self.assertEqual(set(),prune.git_known({"a"*40}));self.assertEqual(set(),prune.git_known({"b"*40}))
        self.assertEqual(1,len(calls))
if __name__=="__main__":unittest.main()
