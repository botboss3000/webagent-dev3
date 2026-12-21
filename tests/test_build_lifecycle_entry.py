"""Lifecycle installation resolves protected bootstrap without weakening fixed paths."""
import types
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec=importlib.util.spec_from_file_location("lifecycle_entry",Path(__file__).resolve().parents[1]/"build-service/lifecycle.py")
lifecycle=importlib.util.module_from_spec(spec);spec.loader.exec_module(lifecycle)

class LifecycleEntryTests(unittest.TestCase):
    def test_source_tree_uses_fixed_install_script(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);(root/"install.py").write_text("# reviewed installer\n");(root/"bootstrap.py").write_text("# installed alternative\n")
            self.assertEqual(lifecycle.installation_entry(root),root/"install.py")

    def test_installed_layout_uses_fixed_protected_bootstrap(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);(root/"bootstrap.py").write_text("# protected installer\n")
            self.assertEqual(lifecycle.installation_entry(root),root/"bootstrap.py")

    def test_missing_and_symlink_entries_are_rejected(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary)
            with self.assertRaises(FileNotFoundError):lifecycle.installation_entry(root)
            (root/"bootstrap.py").write_text("# protected fixture\n");(root/"install.py").symlink_to(root/"bootstrap.py")
            with self.assertRaises(PermissionError):lifecycle.installation_entry(root)

class StaleTreeGuardTests(unittest.TestCase):
    """A tree cut before the installed release must not silently revert it."""
    def layout(self,base,tree,installed):
        import io,tarfile
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup);root=Path(temporary.name)
        folder=root/__import__("hashlib").sha256(str(root).encode()).hexdigest();(folder/"v3/build-service").mkdir(parents=True);release=root/"release";release.mkdir()
        with tarfile.open(folder/"baseline.tar","w")as archive:
            for name,body in base.items():
                info=tarfile.TarInfo("v3/build-service/"+name);info.size=len(body);archive.addfile(info,io.BytesIO(body))
        for name,body in tree.items():(folder/"v3/build-service"/name).write_bytes(body)
        for name,body in installed.items():(release/name).write_bytes(body)
        return folder,release
    def test_tree_cut_before_the_installed_release_is_stale(self):
        tree,release=self.layout(base={"host.py":b"old","executor.py":b"old"},tree={"host.py":b"old","executor.py":b"mine"},
                                 installed={"host.py":b"theirs","executor.py":b"old"})
        self.assertEqual(lifecycle.stale_tree(tree,release),["host.py"])
    def test_tree_based_on_the_installed_release_passes(self):
        tree,release=self.layout(base={"host.py":b"theirs","install.py":b"i"},tree={"host.py":b"mine","install.py":b"i2"},
                                 installed={"host.py":b"theirs","bootstrap.py":b"i","retired-helper.py":b"x"})
        self.assertEqual(lifecycle.stale_tree(tree,release),[])
    def test_tree_that_already_carries_the_installed_bytes_passes(self):
        tree,release=self.layout(base={"host.py":b"old"},tree={"host.py":b"theirs"},installed={"host.py":b"theirs"})
        self.assertEqual(lifecycle.stale_tree(tree,release),[])
    def test_tree_after_an_uninstalled_committed_release_passes(self):
        import hashlib
        blob=hashlib.sha1(b"blob 6\0theirs").hexdigest()
        tree,release=self.layout(base={"host.py":b"newer"},tree={"host.py":b"newer"},installed={"host.py":b"theirs"})
        self.assertEqual(lifecycle.stale_tree(tree,release,lambda name:{blob} if name=="host.py" else set()),[])
        self.assertEqual(lifecycle.stale_tree(tree,release,lambda name:set()),["host.py"])
    def test_tree_cut_before_the_installed_committed_release_is_stale(self):
        """Install A and commit it; B cut from the commit before A must not put A's older bytes back (12-19 setfacl over 2acec2fe)."""
        blob=lifecycle.git_blob
        tree,release=self.layout(base={"host.py":b"older"},tree={"host.py":b"older"},installed={"host.py":b"theirs"})
        newest_first=lambda name:[blob(b"theirs"),blob(b"older")] if name=="host.py" else []
        self.assertEqual(lifecycle.stale_tree(tree,release,newest_first),["host.py"])
        oldest_first=lambda name:[blob(b"older"),blob(b"theirs")] if name=="host.py" else []
        self.assertEqual(lifecycle.stale_tree(tree,release,oldest_first),[])
        # The installing task closed when it committed; its committed bytes still block an older tree.
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,_=self.layout(base={"host.py":b"older"},tree={"host.py":b"theirs"},installed={})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        report={}
        self.assertEqual(lifecycle.stale_tree(tree,release,newest_first,lineage=lineage,tasks={a.name:("task-a","closed")},report=report),["host.py"])
        self.assertNotIn("replaced",report)
    def test_an_install_approved_before_a_commit_is_judged_against_it_when_it_starts(self):
        """4477ac4d: B approved, then A installs and commits, then B starts; the checkout read at start refuses B."""
        import subprocess
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        checkout=root/"checkout";(checkout/"build-service").mkdir(parents=True)
        git=lambda *a:subprocess.run(["git","-c","user.name=t","-c","user.email=t@t","-C",str(checkout),*a],check=True,capture_output=True)
        git("init","-q");(checkout/"build-service/host.py").write_bytes(b"older");git("add","-A");git("commit","-qm","base")
        b,release=self.layout(base={"host.py":b"older"},tree={"host.py":b"older"},installed={"host.py":b"older"})
        self.assertEqual(lifecycle.install_conflict(b,release,checkout,root/"install",root/"state")["stale"],[])
        (checkout/"build-service/host.py").write_bytes(b"theirs");git("commit","-qam","A");(release/"host.py").write_bytes(b"theirs")
        self.assertEqual([h["file"] for h in lifecycle.install_conflict(b,release,checkout,root/"install",root/"state")["stale"]],["host.py"])
    def test_an_installed_uncommitted_tree_is_a_base_only_for_trees_carrying_its_lines(self):
        """Install A, its finish cancelled: B cut from HEAD passes once it carries A's added lines (hints item 1)."""
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,release=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        self.assertEqual(lineage[0]["files"]["host.py"]["added"],["from A"])
        lost,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom B\n"},installed={})
        self.assertEqual(lifecycle.stale_tree(lost,release,lineage=lineage),["host.py"])
        kept,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\nfrom B\n"},installed={})
        self.assertEqual(lifecycle.stale_tree(kept,release,lineage=lineage),[])
        self.assertEqual(lifecycle.stale_tree(kept,release),["host.py"])
    def test_uncommitted_bytes_of_a_closed_task_are_replaced_and_an_open_task_is_named(self):
        """#225: a closed or abandoned task's uncommitted install never blocks; an open one blocks and is named."""
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,release=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        self.assertEqual(lineage[0]["tree"],a.name)
        b,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom B\n"},installed={})
        for status in ("closed","abandoned"):
            report={}
            self.assertEqual(lifecycle.stale_tree(b,release,lineage=lineage,tasks={a.name:("task-a",status)},report=report),[])
            self.assertEqual(report["replaced"],[{"file":"host.py","tree":a.name,"task_id":"task-a","status":status}])
        report={}
        self.assertEqual(lifecycle.stale_tree(b,release,lineage=lineage,tasks={a.name:("task-a","open")},report=report),["host.py"])
        self.assertEqual(lifecycle.describe_holder(report["holders"]["host.py"]),"host.py=task task-a (open)")
        # The holder's own task reinstalling a changed version of its tree is never blocked by its earlier install.
        (a/"v3/build-service/host.py").write_bytes(b"one\nfrom A, revised\n")
        self.assertEqual(lifecycle.stale_tree(a,release,lineage=lineage,tasks={a.name:("task-a","open")}),[])
        # #229: every holder comes before the advice, so a truncated refusal still names them all.
        second={"file":"scheduler.py","tree":"f"*64,"task_id":None,"status":None}
        refusal=lifecycle.stale_refusal("e08dee74abcd",[report["holders"]["host.py"],second])
        self.assertTrue(refusal.startswith("Tree would revert uncommitted installs: host.py=task task-a (open); scheduler.py=tree ffffffffffff. "),refusal)
        lifecycle.record_lineage(root,b,"r2",report.get("replaced",[{"file":"host.py"}]))
        self.assertEqual(lifecycle.read_lineage(root)[-1]["replaced"],[{"file":"host.py"}])
    def test_an_install_over_another_open_tasks_uncommitted_install_stacks_on_it(self):
        """12-18: broker-rebase-live-base2 installed over broker-draft-live-files' uncommitted install and cancelled its release.
        12-19: that refusal blocked every other install instead; the install now stacks (merges the holder in) and the
        holder's release passes because the installed bytes still carry its change (host.py _stacked_carries)."""
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,release=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        # B carries all of A's lines, so the stale check alone lets it through.
        b,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\nfrom B\n"},installed={})
        for status in ("open","releasing"):
            holder=lifecycle.foreign_install(b,lineage,{a.name:("task-a",status)},{a.name:"Chat form tool"})
            self.assertEqual(holder,{"tree":a.name,"task_id":"task-a","status":status,"session":"Chat form tool"})
        self.assertFalse(hasattr(lifecycle,"foreign_refusal"))
        # A takeover is allowed once the holder is closed (release committed) or abandoned.
        for status in ("closed","abandoned"):
            self.assertIsNone(lifecycle.foreign_install(b,lineage,{a.name:("task-a",status)}))
        # The holder's own task may reinstall; an unrecorded tree (operator install) holds nothing.
        self.assertIsNone(lifecycle.foreign_install(a,lineage,{a.name:("task-a","open")}))
        self.assertIsNone(lifecycle.foreign_install(b,lineage,{}))
    def test_a_reverted_install_no_longer_holds_the_broker(self):
        """12-19: host_revert restored the previous release, but the reverted task still refused every install."""
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        b,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom B\n"},installed={})
        tasks={a.name:("task-a","open")}
        self.assertEqual(lifecycle.foreign_install(b,lineage,tasks,running="r1")["task_id"],"task-a")
        self.assertIsNone(lifecycle.foreign_install(b,lineage,tasks,running="r0"))
        # preflight names the holder an install would stack on only while its install is the running broker.
        source=(Path(__file__).resolve().parents[1]/"build-service/host.py").read_text()
        self.assertIn("running=Path(CONFIG[\"service_dir\"]).name",source)
    def test_a_running_check_does_not_hold_the_install_but_release_work_does(self):
        self.assertFalse(lifecycle.holds_install({"status":"running","operation":"check"}))
        self.assertFalse(lifecycle.holds_install({"status":"queued"}))
        self.assertTrue(lifecycle.holds_install({"status":"running","operation":"build_deploy"}))
        # A release paused on a decision holds installs only for decision_hold_seconds (test_install_safety.DecisionParkTests).
        self.assertTrue(lifecycle.holds_install({"status":"needs_decision","operation":"check","finished_at":100.0},now=150.0,hold_seconds=300))
        self.assertFalse(lifecycle.holds_install({"status":"needs_decision","operation":"check","finished_at":100.0},now=400.0,hold_seconds=300))
        self.assertTrue(lifecycle.holds_install({"status":"queued","effects_started":True}))
    def test_an_idle_open_holder_is_named_with_the_takeover_that_clears_it(self):
        """12-18: an open task whose chat stopped held every later install; the refusal names the safe takeover."""
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,release=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1");lineage=lifecycle.read_lineage(root)
        b,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom B\n"},installed={})
        report={}
        idle=lifecycle.HOLDER_IDLE_SECONDS+5
        self.assertEqual(lifecycle.stale_tree(b,release,lineage=lineage,tasks={a.name:("task-a","open",idle)},report=report),["host.py"])
        holder=report["holders"]["host.py"]
        self.assertEqual(holder["idle_seconds"],idle)
        self.assertIn("build_work take_over task_id=task-a, then finish it",lifecycle.stale_refusal("e08dee74abcd",[holder]))
        active={}
        lifecycle.stale_tree(b,release,lineage=lineage,tasks={a.name:("task-a","open",30)},report=active)
        self.assertNotIn("take_over",lifecycle.stale_refusal("e08dee74abcd",[active["holders"]["host.py"]]))
        # The holder an install would stack on carries its idle time too.
        c,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\nfrom C\n"},installed={})
        self.assertEqual(lifecycle.foreign_install(c,lineage,{a.name:("task-a","open",idle)})["idle_seconds"],idle)
    def test_install_conflict_reads_the_broker_task_list(self):
        import json
        root=Path(tempfile.mkdtemp());self.addCleanup(__import__("shutil").rmtree,root)
        a,release=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom A\n"},installed={"host.py":b"one\nfrom A\n"})
        lifecycle.record_lineage(root,a,"r1")
        b,_=self.layout(base={"host.py":b"one\n"},tree={"host.py":b"one\nfrom B\n"},installed={})
        (root/"coordination").mkdir();items=root/"coordination/items.json"
        items.write_text(json.dumps({a.name:{"task_id":"task-a","status":"open"}}))
        conflict=lifecycle.install_conflict(b,release,root,root,root)
        self.assertEqual([h["task_id"] for h in conflict["stale"]],["task-a"]);self.assertEqual(conflict["replaced"],[])
        # Closed with its release not yet completed (no job, or a refused one) still holds its install.
        job="0"*8+"-0000-0000-0000-"+"0"*12
        for record in ({"task_id":"task-a","status":"closed"},{"task_id":"task-a","status":"closed","job_id":job}):
            items.write_text(json.dumps({a.name:record}));(root/(job+".json")).write_text(json.dumps({"status":"failed"}))
            conflict=lifecycle.install_conflict(b,release,root,root,root)
            self.assertEqual([(h["task_id"],h["status"]) for h in conflict["stale"]],[("task-a","releasing")])
        (root/(job+".json")).write_text(json.dumps({"status":"completed"}))
        conflict=lifecycle.install_conflict(b,release,root,root,root)
        self.assertEqual(conflict["stale"],[]);self.assertEqual([h["task_id"] for h in conflict["replaced"]],["task-a"])
    def test_install_checks_the_live_config_against_the_new_release(self):
        """12-18 outage: a tree whose config.py rejected a live setting crash-looped the broker after install."""
        source=(Path(__file__).resolve().parents[1]/"build-service/lifecycle.py").read_text()
        # 12-21: through validate_beside, which tolerates only scheduler keys the running release knows.
        check=source.index('validate_beside(reviewed_config,value,cfg)')
        self.assertLess(check,source.index("atomic(config_path,value)"))
        # 12-20: the live keys the new release keeps are carried over first, then it validates, then the write.
        self.assertLess(source.index("carry_live_keys(value,reviewed_config,args.config)"),check)
    def test_install_refuses_unless_explicitly_overridden(self):
        source=(Path(__file__).resolve().parents[1]/"build-service/lifecycle.py").read_text()
        self.assertIn("--allow-stale-tree",source)
        self.assertIn('if conflict["stale"] and not args.allow_stale_tree:',source)
        # Without the override, another open task's uncommitted install is merged in (stacked), never reverted.
        install=source[source.index("\ndef install(args):"):]
        self.assertLess(install.index('if conflict["stale"] and not args.allow_stale_tree:'),install.index("merged=stack("))

class BootPinTests(unittest.TestCase):
    """Broker installs repoint the boot host's reviewed-release drop-in instead of leaving it stale."""
    def layout(self,text=None):
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup);root=Path(temporary.name)
        install=root/"var/build-service";old=install/"releases"/("a"*64);new=install/"releases"/("b"*64)
        for folder in (old,new):folder.mkdir(parents=True);(folder/"boot_host.py").write_text("# reviewed boot host\n")
        units=root/"units";folder=units/"webagent-boot-development.service.d";folder.mkdir(parents=True)
        if text is not None:(folder/lifecycle.BOOT_PIN).write_text(text.format(old=old))
        value={"instance":"development","install_root":str(install),"service_dir":str(new)}
        return root,units,value,folder/lifecycle.BOOT_PIN,new
    def test_stale_pin_is_backed_up_rewritten_and_only_the_boot_host_restarted(self):
        root,units,value,path,new=self.layout("[Service]\nExecStart=\nExecStart=/usr/bin/python3 -B {old}/boot_host.py\n")
        before=path.read_text();calls=[]
        run=lambda state:lambda argv,check,**_:calls.append(argv) or types.SimpleNamespace(stdout=state+"\n")
        result=lifecycle.repoint_boot(lifecycle.boot_pin(value,units),root/"pin.previous",run("active"))
        self.assertEqual(path.read_text(),"[Service]\nExecStart=\nExecStart=/usr/bin/python3 -B "+str(new)+"/boot_host.py\n")
        self.assertEqual((root/"pin.previous").read_text(),before)
        unit="webagent-boot-development.service"
        self.assertEqual(calls,[["systemctl","daemon-reload"],["systemctl","is-active",unit],["systemctl","reset-failed",unit],["systemctl","restart",unit]])
        self.assertEqual(result["restarted"],unit)
        calls.clear();self.assertFalse(lifecycle.repoint_boot(lifecycle.boot_pin(value,units),root/"pin.previous",run("active"))["changed"])
        self.assertEqual(calls,[])
    def test_operator_stopped_boot_host_is_repointed_but_left_stopped(self):
        root,units,value,path,new=self.layout("[Service]\nExecStart=\nExecStart=/usr/bin/python3 -B {old}/boot_host.py\n");calls=[]
        result=lifecycle.repoint_boot(lifecycle.boot_pin(value,units),root/"pin.previous",lambda argv,check,**_:calls.append(argv) or types.SimpleNamespace(stdout="inactive\n"))
        self.assertIn(str(new)+"/boot_host.py",path.read_text());self.assertIsNone(result["restarted"])
        self.assertEqual(calls,[["systemctl","daemon-reload"],["systemctl","is-active","webagent-boot-development.service"]])
    def test_absent_drop_in_is_left_alone(self):
        _,units,value,path,_=self.layout()
        self.assertIsNone(lifecycle.boot_pin(value,units));self.assertFalse(path.exists())
    def test_unfamiliar_or_symlinked_drop_in_fails_closed(self):
        for text in ("[Service]\nExecStart=/usr/bin/python3 /tmp/boot_host.py\n","ExecStart={old}/boot_host.py\nExecStartPre={old}/boot_host.py\n"):
            _,units,value,_,_=self.layout(text)
            with self.assertRaises(ValueError):lifecycle.boot_pin(value,units)
        root,units,value,path,_=self.layout("ExecStart={old}/boot_host.py\n")
        real=root/"real.conf";path.rename(real);path.symlink_to(real)
        with self.assertRaises(PermissionError):lifecycle.boot_pin(value,units)
    def test_missing_installed_boot_host_never_rewrites_the_pin(self):
        root,units,value,path,new=self.layout("ExecStart={old}/boot_host.py\n");before=path.read_text()
        plan=lifecycle.boot_pin(value,units);(new/"boot_host.py").unlink()
        with self.assertRaises(FileNotFoundError):lifecycle.repoint_boot(plan,root/"pin.previous",lambda argv,check:None)
        self.assertEqual(path.read_text(),before);self.assertFalse((root/"pin.previous").exists())


class InstallQueueTests(unittest.TestCase):
    """#312: ready broker installs go first come, first served; a front that idles past its turn drops back."""
    def test_line_order_turn_expiry_and_departure(self):
        import tempfile
        tasks = {t: ("task-" + t, "open") for t in ("a", "b", "c")}
        with tempfile.TemporaryDirectory() as root:
            turn = lambda tree, now, blocked=False: lifecycle.install_turn(root, tree, tasks, now, 900, blocked)
            self.assertIsNone(turn("a", 0, blocked=True))  # refused by a holder: joins, is front
            self.assertEqual(turn("b", 10, blocked=True)["task_id"], "task-a")
            self.assertEqual(turn("c", 20)["position"], 3)  # free broker, but others wait first
            self.assertIsNone(turn("a", 30))  # the front installs and leaves the line
            self.assertEqual(turn("c", 40)["task_id"], "task-b")
            ahead = turn("c", 40 + 901)  # b idled past its turn: drops behind c
            self.assertIsNone(ahead)
            tasks["b"] = ("task-b", "abandoned")
            self.assertIsNone(turn("a", 2000))  # only open or releasing tasks stay in line
