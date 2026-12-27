"""Reservation acceptance using real broker metadata, never application databases."""
import contextlib,importlib.util,json,os,shutil,sqlite3,tempfile,threading,unittest,hashlib
from pathlib import Path
path=Path(__file__).resolve().parents[1]/"build-service/ownership.py"
spec=importlib.util.spec_from_file_location("ownership",path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
def identity(name):return hashlib.sha256(name.encode()).hexdigest()
class OwnershipTests(unittest.TestCase):
    def setUp(self):
        self.root=tempfile.TemporaryDirectory();self.time=1000
        self.store=m.Ownership(Path(self.root.name)/"ownership.sqlite",lambda:self.time);self.sequence=0
    def tearDown(self):self.store.close();self.root.cleanup()
    def request(self):
        self.sequence+=1;return "ownership-test-"+str(self.sequence)
    def begin(self,name,owner="agent"):
        return self.store.begin(identity(name),owner,name,self.request())
    def acquire(self,value,scopes):
        return self.store.acquire(value["id"],value["owner"],value["revision"],value["epoch"],scopes,self.request())
    def current(self,value):return self.store.get(value["id"])
    def evidence(self,value):
        return {"generation":value["generation"],"release_id":"release","inputs_sha256":"a"*64,"promoted_hashes":{"module.py":"b"*64},"checks":["test-receipt"],"acceptance":["acceptance-receipt"],"commit":"c"*40}
    def test_the_log_stays_between_writes_is_bounded_and_a_clean_stop_leaves_none(self):
        """#563 (12-24): the only connection closed after each write, so each heartbeat deleted, recreated and synced the
        log under the broker lock (10.6 s once). One idle connection keeps it."""
        log=Path(str(self.store.path)+"-wal");value=self.begin("log");first=log.stat().st_ino
        errors=[]
        def beat():
            try:self.store.heartbeat(value["id"],"agent",value["revision"],value["epoch"],self.request())
            except Exception as error:errors.append(error)
        for _ in range(3):
            thread=threading.Thread(target=beat);thread.start();thread.join()  # its thread uses its own connection
        self.assertEqual(([],first),(errors,log.stat().st_ino))
        with contextlib.closing(sqlite3.connect(self.store.path))as db:
            for _ in range(40):db.execute("INSERT INTO events(task,at,event)VALUES('t',1,?)",("x"*1_000_000,));db.commit()
        self.assertLess(log.stat().st_size,12_000_000)  # 40 MB written: written back and reused, not grown
        self.store.close()
        self.assertFalse(log.exists())
        with contextlib.closing(sqlite3.connect(self.store.path))as db:
            self.assertEqual(("ok",),db.execute("PRAGMA integrity_check").fetchone())
        self.assertEqual("log",self.store.get(value["id"])["label"])
    def test_a_confirmed_write_survives_a_crash_and_is_in_every_copy(self):
        """A crash leaves the log beside the database; copies are made with the backup API, or of both files."""
        value=self.begin("kept");folder=Path(self.root.name)
        for ending in ("","-wal"):shutil.copyfile(str(self.store.path)+ending,str(folder/"crashed.sqlite")+ending)
        os.chmod(folder/"crashed.sqlite",0o600)
        after=m.Ownership(folder/"crashed.sqlite");self.addCleanup(after.close)
        self.assertEqual("kept",after.get(value["id"])["label"])
        with contextlib.closing(sqlite3.connect(self.store.path))as source,contextlib.closing(sqlite3.connect(folder/"copy.sqlite"))as copy:
            source.backup(copy);self.assertEqual((1,),copy.execute("SELECT count(*)FROM tasks").fetchone())
    def test_same_module_remains_blocked_until_agent_completion(self):
        """Release and acceptance do not themselves release ownership."""
        a=self.acquire(self.begin("owner"),["module:engine","path:src"])["task"];b=self.begin("waiting")
        self.assertFalse(self.acquire(b,["module:engine"])["acquired"])
        a=self.store.validate(a["id"],a["owner"],a["revision"],a["epoch"],self.evidence(a),self.request())
        self.assertFalse(self.acquire(self.current(b),["module:engine"])["acquired"])
        self.store.complete(a["id"],a["owner"],a["revision"],a["epoch"],self.request())
        self.assertTrue(self.acquire(self.current(b),["module:engine"])["acquired"])
    def test_a_task_with_no_edit_says_nothing_changed(self):
        """#528: finishing a task that never applied an edit said "still waiting for claims"; it now names the cause."""
        task=self.begin("no-edit")
        self.assertEqual((task["state"],task["requested"],task["scopes"]),("waiting",[],[]))
        with self.assertRaisesRegex(PermissionError,"Nothing changed.*Apply an edit first, or abandon the task")as caught:
            self.store.assert_owned(task["id"],task["owner"],task["epoch"],[])
        self.assertEqual(caught.exception.error_kind,"nothing_changed");self.assertTrue(caught.exception.no_effect)
        # A task really waiting behind another's claim keeps the waiting text.
        holder=self.acquire(self.begin("holder"),["module:engine"])["task"];blocked=self.begin("blocked")
        self.assertFalse(self.acquire(blocked,["module:engine"])["acquired"])
        with self.assertRaisesRegex(PermissionError,"still waiting for claims"):
            self.store.assert_owned(blocked["id"],blocked["owner"],blocked["epoch"],[])
    def test_orphaned_release_names_ownership_not_generation(self):
        owner=self.acquire(self.begin("orphaned-release"),["module:engine"])["task"];self.time+=301;self.store.orphan()
        orphan=self.current(owner);self.assertEqual(orphan["state"],"orphaned")
        with self.assertRaisesRegex(ValueError,"orphaned, not owned; renew its heartbeat"):
            self.store.release_deployed_scopes(orphan["id"],orphan["owner"],orphan["revision"],orphan["epoch"],["module:engine"],self.evidence(orphan),self.request())
    def completed_holder_and_waiter(self):
        """Leave an older queued request after its actual holder has explicitly completed."""
        holder=self.acquire(self.begin("queue-holder"),["module:engine"])["task"];self.time+=1
        waiter=self.begin("queue-waiter");self.assertFalse(self.acquire(waiter,["module:engine"])["acquired"])
        holder=self.store.validate(holder["id"],holder["owner"],holder["revision"],holder["epoch"],self.evidence(holder),self.request())
        self.store.complete(holder["id"],holder["owner"],holder["revision"],holder["epoch"],self.request())
        return self.current(waiter)
    def test_empty_scope_orphan_does_not_keep_unacquired_fifo_reservation(self):
        waiter=self.completed_holder_and_waiter();self.time+=301;self.store.orphan();orphan=self.current(waiter)
        self.assertEqual(orphan["state"],"orphaned");self.assertEqual(orphan["scopes"],[]);self.assertEqual(orphan["requested"],["module:engine"])
        self.assertTrue(self.acquire(self.begin("new-after-orphan"),["module:engine"])["acquired"])
        self.assertEqual(self.current(waiter),orphan)
    def test_live_waiting_request_keeps_fifo_priority(self):
        waiter=self.completed_holder_and_waiter();self.time+=1
        result=self.acquire(self.begin("new-after-waiter"),["module:engine"])
        self.assertFalse(result["acquired"]);self.assertEqual(result["blockers"][0]["task_id"],waiter["id"])
    def test_orphaned_held_scopes_still_block_new_work(self):
        owner=self.acquire(self.begin("held-owner"),["module:engine","path:src"])["task"];self.time+=301;self.store.orphan()
        result=self.acquire(self.begin("new-after-held-orphan"),["module:engine","path:src/main.rs"])
        self.assertFalse(result["acquired"]);self.assertEqual(result["blockers"][0]["task_id"],owner["id"])
        self.assertEqual(self.current(owner)["scopes"],["module:engine","path:src"])
    def test_reclaim_orphaned_task_preserves_scopes_and_renews_heartbeat(self):
        owner=self.acquire(self.begin("reclaim-me"),["module:broker","path:build-service/host.py"])["task"];self.time+=301;self.store.orphan()
        orphan=self.current(owner);self.assertEqual(orphan["state"],"orphaned")
        taken=self.store.reclaim(orphan["id"],"admin-owner",self.request(),reason="admin takeover",administrator=True)
        self.assertEqual(taken["owner"],"admin-owner");self.assertEqual(taken["state"],"owned")
        self.assertEqual(taken["scopes"],["module:broker","path:build-service/host.py"])
        self.assertEqual(taken["epoch"],orphan["epoch"]+1);self.assertGreater(taken["revision"],orphan["revision"])
        with self.assertRaises(Exception):
            self.store.heartbeat(orphan["id"],orphan["owner"],orphan["revision"],orphan["epoch"],self.request())
    def test_session_lease_keeps_its_recent_tasks_owned(self):
        """A live app lease keeps the session's own owned task from lapsing, within the bound only."""
        owner=self.acquire(self.begin("lease-kept"),["module:engine"])["task"]
        other=self.acquire(self.begin("lease-other"),["module:broker"])["task"]
        self.time+=1700;self.assertEqual(self.store.keep_alive(owner["owner"],7200),1 if owner["owner"]!=other["owner"] else 2)
        self.time+=301;self.store.orphan(300,1800)
        self.assertEqual(self.current(owner)["state"],"owned")
        self.time+=7200;self.assertEqual(self.store.keep_alive(owner["owner"],7200),0)
        self.time+=1801;self.store.orphan(300,1800);self.assertEqual(self.current(owner)["state"],"orphaned")
        self.assertEqual(self.store.keep_alive(owner["owner"],10**9),0)
    def test_session_lease_keeps_its_queued_task_alive(self):
        """A task queued for claims behind another task does not lapse while its session is live."""
        self.acquire(self.begin("queue-holder"),["module:workspace"])
        queued=self.acquire(self.begin("queue-waiter"),["module:workspace"])["task"]
        self.assertEqual((queued["state"],queued["requested"]),("waiting",["module:workspace"]))
        self.time+=250;self.store.keep_alive(queued["owner"],7200)
        self.time+=100;self.store.orphan(300,1800)
        self.assertEqual(self.current(queued)["state"],"waiting")
    def test_reclaim_refuses_complete_task(self):
        owner=self.acquire(self.begin("done"),["module:engine"])["task"]
        owner=self.store.validate(owner["id"],owner["owner"],owner["revision"],owner["epoch"],self.evidence(owner),self.request())
        owner=self.store.complete(owner["id"],owner["owner"],owner["revision"],owner["epoch"],self.request())
        with self.assertRaisesRegex(ValueError,"not reclaimable"):
            self.store.reclaim(owner["id"],"admin-owner",self.request(),reason="nope",administrator=True)
    def test_scope_holders_use_longer_orphan_threshold(self):
        """P10: a scope holder survives a no-call local check window; a scope-less waiter does not."""
        owner=self.acquire(self.begin("scoped-owner"),["module:workspace"])["task"]
        waiter=self.begin("scoped-waiter");self.assertFalse(self.acquire(waiter,["module:workspace"])["acquired"])
        self.time+=301;self.store.orphan(300,1800)
        self.assertEqual(self.current(owner)["state"],"owned");self.assertEqual(self.current(waiter)["state"],"orphaned")
        self.time+=1500;self.store.orphan(300,1800);self.assertEqual(self.current(owner)["state"],"orphaned")
    def test_unrelated_components_acquire_independently(self):
        for name in ["one","two"]:self.assertTrue(self.acquire(self.begin(name),["module:ability:Developer/"+name])["acquired"])
    def test_correction_invalidates_acceptance_without_releasing_scope(self):
        a=self.acquire(self.begin("one"),["module:engine"])["task"]
        a=self.store.validate(a["id"],a["owner"],a["revision"],a["epoch"],self.evidence(a),self.request())
        a=self.store.edited(a["id"],a["owner"],a["revision"],a["epoch"],self.request())
        self.assertEqual(a["state"],"owned");self.assertEqual(a["evidence"],{});self.assertEqual(a["generation"],1)
        with self.assertRaises(ValueError):self.store.complete(a["id"],a["owner"],a["revision"],a["epoch"],self.request())
    def test_atomic_administrator_handoff_fences_old_owner(self):
        a=self.acquire(self.begin("one"),["module:engine"])["task"];b=self.begin("followup","other")
        r=self.store.transfer(a["id"],"administrator",a["revision"],a["epoch"],b["id"],b["owner"],self.request(),True,"Owner stopped; no effects remain")
        self.assertEqual(r["task"]["scopes"],["module:engine"])
        with self.assertRaises(PermissionError):self.store.assert_owned(a["id"],a["owner"],a["epoch"],["module:engine"])
        self.store.assert_owned(b["id"],b["owner"],r["task"]["epoch"],["module:engine"])
    def test_handoff_requires_owner(self):
        a=self.acquire(self.begin("one"),["module:engine"])["task"];b=self.begin("followup")
        with self.assertRaises(PermissionError):self.store.transfer(a["id"],"imposter",a["revision"],a["epoch"],b["id"],b["owner"],self.request())
        self.assertEqual(self.current(a)["state"],"owned")
    def test_orphan_survives_restart_and_requires_explicit_recovery(self):
        a=self.acquire(self.begin("one"),["module:engine"])["task"];self.time+=301;self.store.orphan()
        reopened=m.Ownership(self.store.path,lambda:self.time);a=reopened.get(a["id"]);self.assertEqual(a["state"],"orphaned")
        with self.assertRaises(PermissionError):reopened.assert_owned(a["id"],a["owner"],a["epoch"],["module:engine"])
        self.assertFalse(self.acquire(self.begin("other"),["module:engine"])["acquired"])
        a=self.store.heartbeat(a["id"],a["owner"],a["revision"],a["epoch"],self.request());self.assertEqual(a["state"],"owned")
    def test_expansion_is_atomic_and_detects_cycle(self):
        a=self.acquire(self.begin("one"),["module:one"])["task"];b=self.acquire(self.begin("two"),["module:two"])["task"]
        r=self.acquire(a,["module:two"]);self.assertFalse(r["acquired"]);self.assertEqual(r["task"]["scopes"],["module:one"])
        with self.assertRaisesRegex(ValueError,"cycle"):self.acquire(b,["module:one"])
    def test_three_owner_cycle_is_rejected_atomically(self):
        """A longer dependency cycle cannot pin all writers indefinitely."""
        a=self.acquire(self.begin("cycle-a"),["module:a"])["task"]
        b=self.acquire(self.begin("cycle-b"),["module:b"])["task"]
        c=self.acquire(self.begin("cycle-c"),["module:c"])["task"]
        self.assertFalse(self.acquire(a,["module:b"])["acquired"])
        self.assertFalse(self.acquire(b,["module:c"])["acquired"])
        with self.assertRaisesRegex(ValueError,"cycle"):self.acquire(c,["module:a"])
        self.assertEqual(self.current(c)["requested"],[])
    def test_overlapping_path_claims_are_advisory_and_form_no_cycle(self):
        """Path claims never wait, so two tasks crossing into each other's directories both acquire."""
        a=self.acquire(self.begin("path-a"),["path:src/a"])["task"]
        b=self.acquire(self.begin("path-b"),["path:src/b"])["task"]
        self.assertTrue(self.acquire(a,["path:src/b/child"])["acquired"])
        self.assertTrue(self.acquire(b,["path:src/a/child"])["acquired"])
        self.assertTrue(m.scope_overlap("path:src/a","path:src/a/child"));self.assertFalse(m.blocking_overlap("path:src/a","path:src/a/child"))
    def test_module_workspace_still_serializes(self):
        self.assertTrue(self.acquire(self.begin("ws-one"),["module:workspace","path:Cargo.toml"])["acquired"])
        result=self.acquire(self.begin("ws-two"),["module:workspace","path:Cargo.lock"])
        self.assertFalse(result["acquired"]);self.assertEqual(result["blockers"][0]["label"],"ws-one")
        for scope in ("execution:rust-build","module:workspace"):self.assertTrue(m.blocking_overlap(scope,scope))
    def test_waiter_does_not_block_current_owner_corrections(self):
        waiting=self.begin("older");active=self.acquire(self.begin("active"),["module:one","path:module/a"])["task"]
        self.assertFalse(self.acquire(waiting,["module:one","path:module"])["acquired"])
        self.assertTrue(self.acquire(active,["module:one","path:module/b"])["acquired"])
    def test_retries_are_exactly_once(self):
        a=self.begin("one");req=self.request();args=(a["id"],a["owner"],a["revision"],a["epoch"],["module:one"],req)
        self.assertEqual(self.store.acquire(*args),self.store.acquire(*args))
        with self.assertRaises(ValueError):self.store.acquire(a["id"],a["owner"],a["revision"],a["epoch"],["module:two"],req)
    def test_directory_scope_does_not_include_prefix_siblings(self):
        a=self.acquire(self.begin("one"),["path:src/agent"])["task"]
        self.store.assert_owned(a["id"],a["owner"],a["epoch"],["path:src/agent/loop.rs"])
        with self.assertRaises(PermissionError):self.store.assert_owned(a["id"],a["owner"],a["epoch"],["path:src/agent-other/x"])
    def test_traversal_and_state_are_rejected(self):
        for p in ["data/config/x","../src","src/../data","target/bin","src//main"]:
            with self.assertRaises(ValueError):m.source_path(p)
    def test_manifest_cannot_hide_compiled_input(self):
        root=Path(self.root.name);folder=root/"abilities/Developer/test";folder.mkdir(parents=True)
        (folder/"plugin.json").write_text(json.dumps({"dispatch":"isolated"}));p="abilities/Developer/test/src/main.rs"
        expected=["module:ability:Developer/test","path:"+p]
        self.assertEqual(m.Components(root).scopes([p]),expected);self.assertEqual(m.Components(root,[p]).scopes([p]),expected)
    def test_root_abilities_folder_reserves_the_same_ability_scope(self):
        root=Path(self.root.name);folder=root/"abilities/Developer/test";folder.mkdir(parents=True)
        (folder/"plugin.json").write_text(json.dumps({"dispatch":"isolated"}))
        p="abilities/Developer/test/src/main.rs"
        self.assertEqual(m.Components(root).scopes([p]),["module:ability:Developer/test","path:"+p])
    def test_docs_and_ability_markdown_hold_only_the_advisory_claim(self):
        root=Path(self.root.name);c=m.Components(root)
        for p in ["docs/build-audit.md","docs/roadmap/x.md","abilities/Developer/test/skills/test.skill.md"]:
            self.assertEqual(c.scopes([p]),[m.ADVISORY_DOCS])
        self.assertEqual(c.scopes(["docs/index.md"]),["module:asset:docs/index.md","path:docs/index.md"])
        self.assertEqual(c.scopes(["docs/a.md","src/app.rs"]),sorted(c.scopes(["src/app.rs"])+[m.ADVISORY_DOCS]))
        for other in [m.ADVISORY_DOCS,"module:general","module:asset:docs/a.md","path:docs/a.md","path:docs"]:
            self.assertFalse(m.scope_overlap(m.ADVISORY_DOCS,other));self.assertFalse(m.scope_overlap(other,m.ADVISORY_DOCS))
    def test_deleted_isolated_manifest_retains_plugin_scope_without_hiding_core_inputs(self):
        """Ability files reserve their ability whether native, isolated, deleted or compiler-attested."""
        import io,tarfile
        root=Path(self.root.name)/"v3";root.mkdir();package="abilities/Developer/removed"
        path=package+"/main.rs";baseline=root.parent/"baseline.tar"
        body=json.dumps({"dispatch":"isolated"}).encode()
        with tarfile.open(baseline,"w")as archive:
            member=tarfile.TarInfo("v3/"+package+"/plugin.json");member.size=len(body);archive.addfile(member,io.BytesIO(body))
        expected=["module:ability:Developer/removed","path:"+path]
        self.assertEqual(m.Components(root).scopes([path]),expected)
        self.assertEqual(m.Components(root,[path]).scopes([path]),expected)
        folder=root/package;folder.mkdir(parents=True);(folder/"main.rs").write_text("new source")
        self.assertEqual(m.Components(root).scopes([path]),expected)
        (folder/"main.rs").unlink();(folder/"plugin.json").write_text('{"dispatch":"native"}')
        self.assertEqual(m.Components(root).scopes([path]),expected)
    def test_symlink_database_rejected(self):
        p=Path(self.root.name)/"link";p.symlink_to(self.store.path)
        with self.assertRaises(PermissionError):m.Ownership(p)

class ReleaseClaimTests(unittest.TestCase):
 setUp=OwnershipTests.setUp
 tearDown=OwnershipTests.tearDown
 request=OwnershipTests.request
 begin=OwnershipTests.begin
 acquire=OwnershipTests.acquire
 current=OwnershipTests.current
 def test_partial_release_fences_old_epoch_preserves_other_claims_and_unblocks(self):
  a=self.acquire(self.begin("release-owner"),["module:engine","module:broker"])["task"]
  args=(a["id"],a["owner"],a["revision"],a["epoch"],["module:engine"],"Defer engine checks",self.request())
  r=self.store.release_scopes(*args);self.assertEqual(r,self.store.release_scopes(*args))
  self.assertEqual(r["scopes"],["module:broker"]);self.assertEqual(r["evidence"],{})
  self.assertTrue(self.acquire(self.begin("engine-writer"),["module:engine"])["acquired"])
  with self.assertRaises(PermissionError):self.store.assert_owned(a["id"],a["owner"],a["epoch"],["module:broker"])
 def test_release_requires_owner_exact_revision_and_held_scope(self):
  a=self.acquire(self.begin("release-validation"),["module:broker"])["task"]
  for who,rev,scopes in (("other",a["revision"],["module:broker"]),(a["owner"],0,["module:broker"]),(a["owner"],a["revision"],["module:engine"])):
   with self.assertRaises((ValueError,PermissionError)):self.store.release_scopes(a["id"],who,rev,a["epoch"],scopes,"Preserve draft",self.request())
  self.assertEqual(self.current(a),a)
 def test_release_all_retains_task_and_allows_reacquisition(self):
  a=self.acquire(self.begin("release-all"),["module:engine"])["task"]
  r=self.store.release_scopes(a["id"],a["owner"],a["revision"],a["epoch"],a["scopes"],"Preserve source for later",self.request())
  self.assertEqual(r["state"],"waiting");self.assertEqual(r["scopes"],[])
  self.assertTrue(self.acquire(r,["module:broker"])["acquired"])

class BrokerTestClassificationTests(unittest.TestCase):
 def test_named_broker_tests_do_not_reserve_engine(self):
  with tempfile.TemporaryDirectory()as root:
   for p in ("tests/test_ui_policy.py","tests/test_admin_build_install.py","tests/test_buildctl_wait.py"):
    self.assertEqual(m.Components(root).scopes([p]),["module:broker","path:"+p])
    self.assertEqual(m.Components(root,[p]).scopes([p]),["module:broker","path:"+p])
 def test_unrelated_tests_hold_only_advisory_claims(self):
  with tempfile.TemporaryDirectory()as root:
   for p in ("tests/test_sandbox.py","tests/test_new_feature.py","tests/fixtures/data.json","tests/helpers.mjs"):
    scopes=m.Components(root).scopes([p])
    self.assertEqual(scopes,["module:asset:"+p,"path:"+p])
    self.assertTrue(all(m.advisory(s)for s in scopes),p)
    self.assertFalse(any(m.blocking_overlap(a,b)for a in scopes for b in scopes),p)
 def test_two_new_test_files_never_block_each_other(self):
  with tempfile.TemporaryDirectory()as root:
   a=m.Components(root).scopes(["tests/test_one.py"]);b=m.Components(root).scopes(["tests/test_two.py"])
   self.assertFalse(any(m.blocking_overlap(x,y)for x in a for y in b))
 def test_ordinary_text_paths_are_advisory_everywhere(self):
  with tempfile.TemporaryDirectory()as root:
   for p in ("README.md","AGENTS.md",".gitignore",".github/workflows/ci.yml","live-files.json","rustfmt.toml","sandbox.py","config/app.toml","plugins/x/manifest.json","plugins/engine/readme.txt","services/other/run.sh","abilities/loose.json"):
    scopes=m.Components(root).scopes([p])
    self.assertTrue(all(m.advisory(s)for s in scopes),(p,scopes))
 def test_shared_build_files_and_binaries_stay_exclusive(self):
  with tempfile.TemporaryDirectory()as root:
   for p in ("build.rs","Dockerfile","Dockerfile.dockerignore","compose.yaml","deploy.sh","tests/fixtures/image.png","assets/font.woff2"):
    scopes=m.Components(root).scopes([p])
    self.assertIn("module:workspace",scopes,p)
   # Cargo.toml and Cargo.lock merge at release (release.merge_cargo_lock for the lock): advisory since 12-20.
   for p in ("Cargo.toml","Cargo.lock"):
    scopes=m.Components(root).scopes([p])
    self.assertTrue(all(m.advisory(s)for s in scopes),(p,scopes))
    self.assertTrue(m.blocking_overlap("module:workspace","module:workspace"))

class UIPathTests(unittest.TestCase):
 def test_ui_files_are_independent_but_legacy_remains_broad(self):
  with tempfile.TemporaryDirectory()as root:
   a=m.Components(root,ui_file_reservations=True).scopes(["ui/chat/a.js"])
   b=m.Components(root,ui_file_reservations=True).scopes(["ui/chat/b.js"])
   self.assertFalse(set(a)&set(b))
   self.assertIn("module:ui:chat",m.Components(root).scopes(["ui/chat/a.js"]))
 def test_web_files_reserve_like_ui_files_not_the_workspace(self):
  with tempfile.TemporaryDirectory()as root:
   a=m.Components(root,ui_file_reservations=True).scopes(["web/chat/a.js"])
   b=m.Components(root,ui_file_reservations=True).scopes(["web/chat/b.js"])
   self.assertFalse(set(a)&set(b));self.assertNotIn("module:workspace",a)
   self.assertEqual(m.Components(root).scopes(["web/chat/a.js"]),["module:web:chat","path:web/chat/a.js"])
 def test_compiler_attestation_does_not_widen_file_and_directory_claims(self):
  with tempfile.TemporaryDirectory()as root:
   c=m.Components(root,["ui/chat/embedded.js"],ui_file_reservations=True)
   self.assertEqual(c.scopes(["ui/chat"]),["path:ui/chat"])
   self.assertEqual(c.scopes(["ui/chat/embedded.js"]),["path:ui/chat/embedded.js"])

class LegacyUIReservationTests(unittest.TestCase):
 def test_legacy_module_still_excludes_new_disjoint_paths_in_that_component(self):
  self.assertTrue(m.scope_overlap("module:ui:chat","path:ui/chat/disjoint.js"))
  self.assertTrue(m.scope_overlap("path:ui/chat/new.js","module:ui:chat"))
  self.assertFalse(m.scope_overlap("module:ui:chat","path:ui/chat-other/a.js"))
  self.assertFalse(m.scope_overlap("path:ui/chat/a.js","path:ui/chat/b.js"))

class SubmissionBindingTests(unittest.TestCase):
    setUp=OwnershipTests.setUp
    tearDown=OwnershipTests.tearDown
    request=OwnershipTests.request
    begin=OwnershipTests.begin
    acquire=OwnershipTests.acquire
    current=OwnershipTests.current

    def test_submission_binding_is_atomic_receipted_and_epoch_fenced(self):
        value=self.acquire(self.begin("submitted-owner"),["module:engine"])["task"]
        args=(value["id"],value["owner"],value["revision"],value["epoch"],"a"*64,"submitted-first")
        result=self.store.submitted(*args)
        self.assertEqual(self.store.submitted(*args),result)
        self.assertEqual(result["evidence"]["submission"],
                         {"inputs_sha256":"a"*64,"epoch":value["epoch"],"generation":value["generation"]+1})
        with self.assertRaisesRegex(ValueError,"Request ID reused"):
            self.store.submitted(*args[:-2],"b"*64,args[-1])
        reopened=m.Ownership(self.store.path,lambda:self.time)
        self.assertEqual(reopened.get(value["id"])["evidence"],result["evidence"])
        released=self.store.release_scopes(result["id"],result["owner"],result["revision"],result["epoch"],result["scopes"],"fixture yield","submitted-release")
        self.assertEqual(released["evidence"],{})
        with self.assertRaisesRegex(ValueError,"Stale"):
            self.store.submitted(result["id"],result["owner"],released["revision"],result["epoch"],"a"*64,"submitted-stale")
        for invalid in ("", "short", None):
            with self.assertRaises(ValueError):
                self.store.submitted(released["id"],released["owner"],released["revision"],released["epoch"],invalid,"submitted-invalid")


class CargoModuleReservationTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.root=Path(self.temp.name)/"v3";self.root.mkdir()
        self.write("Cargo.toml",'[package]\nname="app"\nversion="0.1.0"\n[workspace]\nmembers=["crates/modules/models","crates/modules/diagnostics"]\n[dependencies]\nmodels={path="crates/modules/models"}\n')
        self.write("crates/modules/models/Cargo.toml",'[package]\nname="models"\nversion="0.1.0"\n')
        self.write("crates/modules/diagnostics/Cargo.toml",'[package]\nname="diagnostics"\nversion="0.1.0"\n')
        self.write("crates/modules/models/src/private.rs","fn helper() {}\n")
        self.write("crates/modules/diagnostics/src/private.rs","fn helper() {}\n")
    def tearDown(self):self.temp.cleanup()
    def write(self,path,text):
        p=self.root/path;p.parent.mkdir(parents=True,exist_ok=True);p.write_text(text)
    def scopes(self,path,patch=None):return m.Components(self.root).scopes([path],patch)
    def test_private_modules_and_same_module_writers_all_acquire(self):
        db=m.Ownership(Path(self.temp.name)/"claims.sqlite")
        def acquire(name,path):
            v=db.begin(identity(name),name,name,"begin-"+name)
            return db.acquire(v['id'],name,v['revision'],v['epoch'],self.scopes(path),"acquire-"+name)
        self.assertTrue(acquire('models','crates/modules/models/src/private.rs')['acquired'])
        self.assertTrue(acquire('diagnostics','crates/modules/diagnostics/src/private.rs')['acquired'])
        self.assertTrue(acquire('models-again','crates/modules/models/src/other.rs')['acquired'])
    def test_two_code_tasks_on_one_file_never_wait_so_no_wait_cycle_forms(self):
        self.write('src/app.rs','fn a() {}\nfn b() {}\n')
        db=m.Ownership(Path(self.temp.name)/'claims.sqlite');held={}
        for name in ('first','second'):
            v=db.begin(identity(name),name,name,'begin-'+name)
            r=db.acquire(v['id'],name,v['revision'],v['epoch'],self.scopes('src/app.rs'),'acquire-'+name)
            self.assertTrue(r['acquired'],name);self.assertEqual(r['task']['requested'],[]);held[name]=r['task']
        with db.connect()as c:
            for name,task in held.items():self.assertEqual(db.blockers(task,task['scopes'],c),[],name)
    def test_public_module_and_general_writer_can_acquire_concurrently(self):
        self.write('crates/modules/models/src/public.rs','pub fn value() -> u8 { 1 }\n')
        self.write('src/app.rs','fn app() {}\n')
        db=m.Ownership(Path(self.temp.name)/'claims.sqlite')
        for name,path in [('models','crates/modules/models/src/public.rs'),('general','src/app.rs')]:
            value=db.begin(identity(name),name,name,'begin-'+name)
            result=db.acquire(value['id'],name,value['revision'],value['epoch'],self.scopes(path),'claim-'+name)
            self.assertTrue(result['acquired'])
        self.assertEqual(m.Components(self.root).scopes(['crates/modules/models/src/public.rs','src/app.rs']),
            ['module:backend:models','module:general','path:crates/modules/models/src/public.rs','path:src/app.rs'])
    def test_docs_tasks_never_block_each_other_or_code_tasks(self):
        self.write('src/app.rs','fn app() {}\n')
        db=m.Ownership(Path(self.temp.name)/'claims.sqlite')
        held={}
        for name,paths in [('doc-one',['docs/build-audit.md']),('doc-two',['docs/build-audit.md','abilities/A/b/skill.md']),
                           ('code',['src/app.rs','docs/build-audit.md'])]:
            value=db.begin(identity(name),name,name,'begin-'+name)
            result=db.acquire(value['id'],name,value['revision'],value['epoch'],m.Components(self.root).scopes(paths),'claim-'+name)
            self.assertTrue(result['acquired'],name);held[name]=result['task']
        again=db.acquire(held['doc-one']['id'],'doc-one',held['doc-one']['revision'],held['doc-one']['epoch'],
                         m.Components(self.root).scopes(['docs/other.md']),'claim-doc-one-again')
        self.assertTrue(again['acquired'])
    def test_tools_files_reserve_only_their_own_asset(self):
        self.assertEqual(self.scopes('tools/harness-bridge/harness-bridge.py'),
            ['module:asset:tools/harness-bridge/harness-bridge.py','path:tools/harness-bridge/harness-bridge.py'])
    def test_brand_files_reserve_only_their_own_asset(self):
        self.assertEqual(self.scopes('brand/icon-192.png'),['module:asset:brand/icon-192.png','path:brand/icon-192.png'])
    def test_patch_exports_in_other_files_do_not_contaminate_claims(self):
        self.assertEqual(self.scopes('crates/modules/models/src/private.rs','+pub struct Elsewhere;\n'),
            ['module:backend:models','path:crates/modules/models/src/private.rs'])
    def test_export_reserves_only_edited_file_owner(self):
        self.write('crates/modules/models/src/public.rs','pub struct Item;\n')
        scopes=self.scopes('crates/modules/models/src/public.rs')
        self.assertNotIn('module:general',scopes);self.assertIn('module:backend:models',scopes)
        self.assertNotIn('module:backend:diagnostics',scopes);self.assertNotIn('module:engine',scopes)
    def test_checked_patch_exports_do_not_reserve_unedited_consumers(self):
        scopes=self.scopes('crates/modules/models/src/private.rs','+pub struct Export;\n')
        self.assertNotIn('module:general',scopes)
        self.assertNotIn('module:general',self.scopes('crates/modules/models/src/private.rs'))
    def test_transitive_dependencies_do_not_expand_write_ownership(self):
        self.write('crates/middle/Cargo.toml','[package]\nname="middle"\nversion="0.1.0"\n[target.\'cfg(unix)\'.dependencies]\nmodels={path="../modules/models"}\n')
        self.write('Cargo.toml','[package]\nname="app"\nversion="0.1.0"\n[workspace.dependencies]\nmiddle={path="crates/middle"}\n[dependencies]\nmiddle={workspace=true}\n')
        scopes=self.scopes('crates/modules/models/Cargo.toml')
        self.assertNotIn('module:general',scopes);self.assertNotIn('module:crate:crates/middle',scopes)
    def test_baseline_owner_survives_removed_dependency_or_manifest(self):
        import io,tarfile
        with tarfile.open(self.root.parent/'baseline.tar','w')as archive:
            for p in self.root.rglob('Cargo.toml'):
                raw=p.read_bytes();item=tarfile.TarInfo('v3/'+str(p.relative_to(self.root)));item.size=len(raw);archive.addfile(item,io.BytesIO(raw))
        self.write('Cargo.toml','[package]\nname="app"\nversion="0.1.0"\n')
        (self.root/'crates/modules/models/Cargo.toml').unlink()
        self.assertEqual(self.scopes('crates/modules/models/Cargo.toml'),['module:backend:models','path:crates/modules/models/Cargo.toml'])
    def test_unknown_or_invalid_inventory_uses_the_source_layout(self):
        self.assertEqual(self.scopes('crates/unknown/src/lib.rs'),['module:crate:crates/unknown','path:crates/unknown/src/lib.rs'])
        self.write('crates/modules/models/Cargo.toml','invalid toml = [')
        self.assertEqual(self.scopes('crates/modules/models/src/private.rs'),['module:backend:models','path:crates/modules/models/src/private.rs'])
    def test_broker_tests_reserve_module_broker_not_workspace(self):
        for path in ['tests/test_engine_components.py','tests/test_admin_build.py','tests/test_build_service.py']:
            self.assertEqual(self.scopes(path),['module:broker','path:'+path])
        self.assertEqual(self.scopes('tests/test_python_build.py'),['module:asset:tests/test_python_build.py','path:tests/test_python_build.py'])
    def test_legacy_engine_is_an_ordinary_token(self):
        for scope in ['module:backend:models','module:general','module:crate:crates/helper','module:engine-component:loop','path:src/main.rs']:
            self.assertFalse(m.scope_overlap('module:engine',scope));self.assertFalse(m.scope_overlap(scope,'module:engine'))
        self.assertTrue(m.scope_overlap('module:engine','module:engine'))
        self.assertFalse(m.scope_overlap('module:backend:models','module:backend:diagnostics'))
        self.assertFalse(m.scope_overlap('module:engine','module:broker'))
    def test_compiler_attestation_does_not_turn_private_rust_into_shared_contract(self):
        path='crates/modules/models/src/private.rs'
        self.assertNotIn('module:general',m.Components(self.root,[path]).scopes([path]))
        embedded='crates/modules/models/defaults.json';self.write(embedded,'{}')
        self.assertEqual(m.Components(self.root,[embedded]).scopes([embedded]),['module:backend:models','path:'+embedded])
    def test_baseline_public_surface_does_not_expand_write_ownership(self):
        import io,tarfile
        path='crates/modules/models/src/private.rs';raw=b'pub struct Previous;'
        with tarfile.open(self.root.parent/'baseline.tar','w')as archive:
            item=tarfile.TarInfo('v3/'+path);item.size=len(raw);archive.addfile(item,io.BytesIO(raw))
        self.assertNotIn('module:general',self.scopes(path))
    def test_directory_claim_covers_contained_owners_only(self):
        self.assertIn('module:backend:models',self.scopes('crates/modules'))
        self.assertIn('module:backend:diagnostics',self.scopes('crates/modules'))
        self.assertNotIn('module:general',self.scopes('crates/modules'))
    def test_existing_component_scope_survives_cargo_discovery(self):
        self.write('crates/boot-service/Cargo.toml','[package]\nname="boot"\nversion="0.1.0"\n')
        self.write('crates/boot-service/src/helper.rs','fn helper() {}')
        self.assertIn('module:engine-component:boot-supervisor',self.scopes('crates/boot-service/src/helper.rs'))
    def test_symlink_inventory_cannot_narrow_claims(self):
        p=self.root/'crates/modules/models/Cargo.toml';p.rename(p.with_suffix('.real'));p.symlink_to(p.with_suffix('.real').name)
        self.assertEqual(self.scopes('crates/modules/models/src/private.rs'),['module:backend:models','path:crates/modules/models/src/private.rs'])

    def test_general_owns_unsplit_application_source(self):
        self.write('src/chat.rs','fn chat() {}')
        self.assertEqual(self.scopes('src/chat.rs'),['module:general','path:src/chat.rs'])
    def test_unregistered_manifest_cannot_split_an_existing_owner(self):
        self.write('crates/modules/models/child/Cargo.toml','[package]\nname="child"\nversion="0.1.0"\n')
        self.write('crates/modules/models/child/src/helper.rs','fn helper() {}')
        self.assertIn('module:backend:models',self.scopes('crates/modules/models/child/src/helper.rs'))
        self.assertNotIn('module:crate:crates/modules/models/child',self.scopes('crates/modules/models/child/src/helper.rs'))
    def patch_for(self,changes):
        """Build a git-style patch that changes or adds these files."""
        import difflib
        out=[]
        for path,new in changes.items():
            p=self.root/path;old=p.read_text().splitlines(True)if p.exists()else[]
            body=difflib.unified_diff(old,new.splitlines(True),'a/'+path if old else'/dev/null','b/'+path)
            out.append(f'diff --git a/{path} b/{path}\n'+(''if old else'new file mode 100644\n')+''.join(body))
        return ''.join(out)
    def test_crate_registered_by_the_patch_reserves_its_own_scope(self):
        root=(self.root/'Cargo.toml').read_text().replace('"crates/modules/diagnostics"]','"crates/modules/diagnostics","crates/modules/storage"]')
        patch=self.patch_for({'Cargo.toml':root,'crates/modules/storage/Cargo.toml':'[package]\nname="storage"\nversion="0.1.0"\n'})
        self.assertEqual(self.scopes('crates/modules/storage/src/lib.rs',patch),
            ['module:backend:storage','path:crates/modules/storage/src/lib.rs'])
        self.assertEqual(self.scopes('crates/modules/storage/src/lib.rs'),['module:backend:storage','path:crates/modules/storage/src/lib.rs'])
        self.assertFalse((self.root/'crates/modules/storage').exists())
    def test_unregistered_crate_in_patch_cannot_split_an_owner(self):
        patch=self.patch_for({'crates/modules/models/child/Cargo.toml':'[package]\nname="child"\nversion="0.1.0"\n'})
        scopes=self.scopes('crates/modules/models/child/src/helper.rs',patch)
        self.assertIn('module:backend:models',scopes);self.assertNotIn('module:crate:crates/modules/models/child',scopes)
    def test_manifest_patch_that_does_not_apply_falls_back_to_the_layout(self):
        patch=self.patch_for({'crates/modules/models/Cargo.toml':'[package]\nname="models"\nversion="0.2.0"\n'})
        self.write('crates/modules/models/Cargo.toml','[package]\nname="models-moved"\nversion="0.1.0"\n')
        self.assertEqual(self.scopes('crates/modules/models/src/private.rs',patch),['module:backend:models','path:crates/modules/models/src/private.rs'])
    def test_shared_build_files_fence_only_each_other(self):
        db=m.Ownership(Path(self.temp.name)/'workspace-claims.sqlite')
        def acquire(name,path):
            v=db.begin(identity(name),name,name,'begin-'+name)
            return db.acquire(v['id'],name,v['revision'],v['epoch'],self.scopes(path),'claim-'+name)['acquired']
        # 12-20: Cargo.toml and Cargo.lock merge at release (line merge; Cargo.lock per package), so they no longer
        # take module:workspace and two crate-adding tasks both apply. The other shared build files still fence.
        self.assertEqual(self.scopes('Cargo.lock'),['module:asset:Cargo.lock','path:Cargo.lock'])
        self.assertNotIn('module:workspace',self.scopes('Cargo.toml'))
        self.assertTrue(acquire('lock','Cargo.lock'))
        self.assertTrue(acquire('models','crates/modules/models/src/private.rs'))
        self.assertTrue(acquire('general','src/app.rs'))
        self.assertTrue(acquire('manifest','Cargo.toml'))
        self.assertTrue(acquire('second-lock','Cargo.lock'))
        self.assertEqual(self.scopes('build.rs'),['module:workspace','path:build.rs'])
        self.assertTrue(acquire('build','build.rs'))
        self.assertFalse(acquire('docker','Dockerfile'))
    def test_no_path_derives_the_legacy_global_scope(self):
        self.write('crates/modules/models/Cargo.toml','invalid toml = [')
        for path in ['Cargo.toml','Cargo.lock','build.rs','Dockerfile','crates/unknown/src/lib.rs','crates/modules/models/src/private.rs',
            'crates/engine-service/src/lib.rs','crates/context-contracts/src/lib.rs','src/main.rs','tests/test_sandbox.py',
            'plugins/engine/new/component.json','abilities/Core/base/runtime.rs','config/chat.json']:
            self.assertNotIn('module:engine',m.Components(self.root,[path]).scopes([path]),path)
    def test_invalid_cargo_table_falls_back_to_the_layout_without_blocking_repair(self):
        self.write('crates/modules/models/Cargo.toml','[package]\nname="models"\nversion="0.1.0"\ntarget=1\n')
        self.write('Cargo.toml','target=1\n[package]\nname="app"\nversion="0.1.0"\n[dependencies]\nmodels={path="crates/modules/models"}\n')
        self.assertEqual(self.scopes('crates/modules/models/Cargo.toml'),['module:backend:models','path:crates/modules/models/Cargo.toml'])
