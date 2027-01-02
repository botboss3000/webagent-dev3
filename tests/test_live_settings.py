"""12-30, user request "make as many settings as possible live editable": the broker takes an edited settings file over
without a restart (README "Live settings"), and Rust checks leave the server to a compiling release while the sidekick
can take them (README "Checks wait for the sidekick")."""
import copy,importlib.util,io,json,os,tempfile,threading,time,types,unittest,uuid
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import Mock,patch
import test_admin_build as fixtures
import test_sidekick_checks as sidekick_fixtures
host=fixtures.host;config=host._config_module;executor=sidekick_fixtures.executor
SERVICE=Path(__file__).resolve().parents[1]/"build-service"
def load(name,file):
    spec=importlib.util.spec_from_file_location(name,SERVICE/file);module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
SIDEKICK={"enabled":True,"host":"h","user":"u","key":"/etc/webagent/k","known_hosts":"/etc/webagent/kh","pause_seconds":1800,"max_failures":3,"trust_test_failures":True,"compile_ahead":"off"}


class GroupTests(unittest.TestCase):
    def test_every_setting_is_in_exactly_one_group_and_exists(self):
        named=config.ADOPT_KEYS|config.IDLE_KEYS|config.RESOURCE_KEYS
        self.assertEqual(named-config.SCHEDULER_KEYS-{"install_drain_seconds"},set())
        self.assertFalse(config.IDLE_KEYS&(config.ADOPT_KEYS|config.RESOURCE_KEYS));self.assertFalse(config.ADOPT_KEYS&config.RESOURCE_KEYS)
        self.assertLessEqual(config.HELPER_KEYS,config.ADOPT_KEYS)
    def test_identity_paths_and_topology_need_a_restart(self):
        for key in("mode","local_operator","operators","secret_env_names","container_capacity","worker_container","ui_test_image","session_reconcile","authorship_gate","board","package_cache_enabled","task_aware_cleanup"):
            self.assertEqual(config.how_applied(key),"restart",key)
    def test_the_sidekicks_machine_and_key_never_change_live(self):
        old={"port":1,"scheduler":{"sidekick":SIDEKICK}}
        plan=config.adoption(old,{"port":1,"scheduler":{"sidekick":{**SIDEKICK,"host":"evil","key":"/etc/webagent/other","pause_seconds":60}}})
        self.assertEqual(plan["live"]["sidekick"],{**SIDEKICK,"pause_seconds":60});self.assertEqual(plan["restart"],["sidekick (its machine or key)"])
        plan=config.adoption(old,{"port":2,"scheduler":{"sidekick":SIDEKICK}})
        self.assertEqual((plan["live"],plan["restart"]),({},["port"]))
    def test_the_view_compared_for_a_restart_ignores_live_settings_only(self):
        base={"port":1,"scheduler":{"mode":"enforce","max_phases":8,"test_threads":8,"cpu_priority":"balanced","sidekick":SIDEKICK}}
        def view(**changes):return config.restart_view({**base,"scheduler":{**base["scheduler"],**changes}})
        self.assertEqual(view(max_phases=4,test_threads=2,cpu_priority="broker",sidekick={**SIDEKICK,"max_failures":9}),config.restart_view(base))
        self.assertNotEqual(view(mode="observe"),config.restart_view(base));self.assertNotEqual(view(sidekick={**SIDEKICK,"host":"x"}),config.restart_view(base))
    def test_the_new_settings_are_bounded(self):
        with patch.object(config.pwd,"getpwnam",side_effect=accounts()):
            value=config.defaults()
            self.assertEqual((value["scheduler"]["checks_wait_for_sidekick"],value["scheduler"]["checks_sidekick_wait_minutes"]),(True,20))
            for bad in({"filtered_tests_on_sidekick":1},{"checks_wait_for_sidekick":1},{"checks_sidekick_wait_minutes":0},{"checks_sidekick_wait_minutes":61}):
                with self.assertRaises(ValueError):config.validate({**value,"scheduler":{**value["scheduler"],**bad}})


def accounts():
    uids={}
    return lambda name:types.SimpleNamespace(pw_name=name,pw_uid=uids.setdefault(name,2300+len(uids)),pw_gid=2300,pw_dir="/srv/build-home")


class AdoptTests(unittest.TestCase):
    """A real broker with a settings file; only the root-ownership check of config.load is replaced."""
    def setUp(self):
        self.temporary=tempfile.TemporaryDirectory();root=Path(self.temporary.name);self.file=root/"build-service.json"
        patch.object(config.pwd,"getpwnam",side_effect=accounts()).start();self.addCleanup(patch.stopall)
        self.start=config.validate(config.defaults());self.raw={k:copy.deepcopy(v)for k,v in self.start.items()if k not in config.DERIVED_KEYS}
        patch.object(host,"CONFIG",copy.deepcopy(self.start)).start()
        patch.object(config,"load",side_effect=lambda path=None,newer_keys=True:config.validate(json.loads(self.file.read_text()),newer_keys=newer_keys)).start()
        patch.dict(os.environ,{"WEBAGENT_BUILD_CONFIG":str(self.file)}).start()
        self.write();self.broker=host.Broker(root/"jobs",fixtures.FakeRunner())
        self.logs=[];patch.object(host,"broker_log",side_effect=self.logs.append).start()
    def tearDown(self):self.broker.shutdown();self.temporary.cleanup()
    def write(self,**changes):
        self.raw["scheduler"].update(changes);self.file.write_text(json.dumps(self.raw)+" "*len(changes));os.utime(self.file,ns=(time.time_ns(),time.time_ns()))
    @property
    def policy(self):return host.CONFIG["scheduler"]
    def test_live_settings_reach_every_reader_without_a_restart(self):
        self.write(max_rust_checks=3,max_phases=6,park_after_minutes=20,ui_test_concurrency=3)
        report=self.broker.adopt_settings()
        self.assertEqual(report["changed"],["max_phases","max_rust_checks","park_after_minutes","ui_test_concurrency"])
        self.assertEqual((self.policy["max_rust_checks"],self.policy["ui_test_concurrency"]),(3,3))
        self.assertEqual(self.broker.resources.policy["max_phases"],6)
        self.assertEqual(self.broker.scheduler.config["scheduler"]["max_rust_checks"],3)
        self.assertEqual(self.broker.scheduler.failure_grace,20*60)  # a copy made at start is refreshed
        self.assertTrue(any("max_rust_checks: 2 -> 3" in line for line in self.logs))
    def test_an_unchanged_file_is_not_read_again(self):
        self.broker.adopt_settings();config.load.reset_mock();self.broker.adopt_settings();config.load.assert_not_called()
    def test_an_invalid_file_changes_nothing_and_is_named_once(self):
        self.write(max_rust_checks=99,max_phases=6)
        for _ in range(2):self.assertIn("max_rust_checks",self.broker.adopt_settings()["refused"])
        self.assertEqual((self.policy["max_phases"],self.policy["max_rust_checks"]),(8,2));self.assertEqual(len(self.logs),1)
        self.write(max_rust_checks=3);self.assertNotIn("refused",self.broker.adopt_settings());self.assertEqual(self.policy["max_rust_checks"],3)
    def test_a_restart_setting_waits_and_is_named_while_live_ones_apply(self):
        self.write(worker_container=True,max_rust_checks=3)
        self.assertEqual(self.broker.adopt_settings()["restart"],["worker_container"])
        self.assertFalse(self.policy["worker_container"]);self.assertEqual(self.policy["max_rust_checks"],3)
    def test_keys_of_a_newer_release_are_named_also_inside_a_group(self):
        self.write(newer_key=1,fast_lane={**self.raw["scheduler"]["fast_lane"],"newer_part":1})
        self.assertEqual(self.broker.adopt_settings()["unknown"],["fast_lane.newer_part","newer_key"])
    def test_a_jobs_thread_count_changes_only_when_no_job_runs(self):
        self.broker.active_jobs.add("running");self.write(test_threads=6)
        self.assertEqual(self.broker.adopt_settings()["between_jobs"],["test_threads"]);self.assertEqual(self.policy["test_threads"],8)
        with self.broker.lock:self.broker._adopt_between_jobs()
        self.assertEqual(self.policy["test_threads"],8)
        self.broker.active_jobs.clear()
        with self.broker.lock:self.broker._start_next()
        self.assertEqual(self.policy["test_threads"],6);self.assertEqual(self.broker.settings_report["between_jobs"],[])
    def test_a_release_set_aside_for_its_audit_still_counts_as_that_job(self):
        for waiting in({"status":"parked"},{"status":"queued","rebuild_on_resume":"text"}):
            self.write(test_threads=6);job={"job_id":"a",**waiting}
            with patch.object(self.broker,"jobs",{"a":job}):
                self.assertEqual(self.broker.adopt_settings()["between_jobs"],["test_threads"]);self.assertEqual(self.policy["test_threads"],8)
                job.update(status="completed")
                with self.broker.lock:self.broker._adopt_between_jobs()
            self.assertEqual(self.policy["test_threads"],6);self.write(test_threads=8);self.broker.adopt_settings();self.assertEqual(self.policy["test_threads"],8)
    def test_undoing_an_edit_drops_what_still_waited(self):
        self.broker.active_jobs.add("running");self.write(test_threads=6);self.broker.adopt_settings()
        self.write(test_threads=8);self.assertEqual(self.broker.adopt_settings()["between_jobs"],[]);self.broker.active_jobs.clear()
        with self.broker.lock:self.broker._adopt_between_jobs()
        self.assertEqual(self.policy["test_threads"],8)
    def test_cpu_policy_goes_through_the_helper_and_is_tried_again(self):
        self.write(cpu_priority="broker")
        with patch.object(self.broker,"reload_resource_policy",side_effect=ValueError("helper mismatch"))as reload:
            self.assertIn("helper mismatch",self.broker.adopt_settings()["waiting"]["CPU and memory policy"])
            self.assertEqual(self.policy["cpu_priority"],"balanced");self.broker.adopt_settings();self.assertEqual(reload.call_count,2)
        self.assertEqual(reload.call_args.args[0]["expected_policy_sha256"],self.broker.resources.resource_policy()["sha256"])
    def test_cpu_floors_above_the_budget_wait(self):
        self.write(cpu_floor_millis={"default":200},max_rust_checks=3)
        with patch.object(self.broker.resources,"floors_fit",return_value=False):report=self.broker.adopt_settings()
        self.assertIn("cpu_floor_millis",report["waiting"]);self.assertNotIn("default",{k for k,v in self.policy["cpu_floor_millis"].items()if v==200})
        self.assertEqual(self.policy["max_rust_checks"],3)
        self.assertEqual(self.broker.adopt_settings()["waiting"],{});self.assertEqual(self.policy["cpu_floor_millis"],{"default":200})
    def test_the_view_needs_an_operator_and_hides_the_machine_and_key(self):
        self.policy["sidekick"]=dict(SIDEKICK)
        with self.assertRaises(PermissionError):self.broker.settings_request({"user_id":"someone"},{"action":"show"})
        with self.assertRaises(ValueError):self.broker.settings_request({"local_caller":True},{"action":"set"})
        view=self.broker.settings_request({"local_caller":True,"user_id":"codex-local"},{"action":"show"})
        self.assertEqual(view["settings"]["max_rust_checks"]["applies"],"live");self.assertEqual(view["settings"]["mode"]["applies"],"restart")
        self.assertNotIn("/etc/webagent",json.dumps(view));self.assertNotIn("secret_env_names",view["settings"])


class FileChangeTests(unittest.TestCase):
    """lifecycle.py settings: the root half of `buildctl settings --set`."""
    def setUp(self):
        self.lifecycle=load("live_settings_lifecycle","lifecycle.py");self.temporary=tempfile.TemporaryDirectory();self.addCleanup(self.temporary.cleanup)
        self.file=Path(self.temporary.name)/"build-service.json";cfg=self.lifecycle.cfg
        for p in(patch.object(cfg.pwd,"getpwnam",side_effect=accounts()),patch.object(self.lifecycle.os,"geteuid",return_value=0),patch.object(self.lifecycle,"secure_dirs",lambda path:Path(path).mkdir(exist_ok=True)),
                 patch.object(self.lifecycle.os,"fstat",side_effect=lambda fd,real=os.fstat:types.SimpleNamespace(st_uid=0,st_nlink=1,st_mode=real(fd).st_mode&~0o022)),
                 patch.object(cfg,"load",side_effect=lambda path:cfg.validate(json.loads(Path(path).read_text()),newer_keys=True))):p.start();self.addCleanup(p.stop)
        value=cfg.defaults();value["scheduler"]={"max_rust_checks":2,"sidekick":SIDEKICK,"a_future_key":1};self.file.write_text(json.dumps(value))
    def change(self,*changes):return self.lifecycle.change_settings(str(self.file),list(changes))
    def policy(self):return json.loads(self.file.read_text())["scheduler"]
    def test_it_writes_several_changes_at_once_and_keeps_the_old_file(self):
        before=self.file.read_text()
        result=self.change("max_rust_checks=3","release_priority.weight=16","cpu_priority=broker","sidekick.pause_seconds=600")
        policy=self.policy();self.assertEqual((policy["max_rust_checks"],policy["release_priority"]["weight"],policy["cpu_priority"]),(3,16,"broker"))
        self.assertEqual(policy["sidekick"],{**SIDEKICK,"pause_seconds":600});self.assertEqual(policy["a_future_key"],1)
        self.assertEqual(Path(result["previous"]).read_text(),before)
        self.change("max_rust_checks=default");self.assertNotIn("max_rust_checks",self.policy())
    def test_no_change_while_an_install_may_put_the_file_back(self):
        value=json.loads(self.file.read_text());value["state_root"]=str(self.file.parent/"state");self.file.write_text(json.dumps(value));before=self.file.read_text()
        flag=self.file.parent/"state/coordination/maintenance.json";flag.parent.mkdir(parents=True);flag.write_text(json.dumps({"drained":True,"task_id":"some-install"}))
        with self.assertRaisesRegex(RuntimeError,"Nothing was changed.*some-install"):self.change("max_rust_checks=3")
        self.assertEqual(self.file.read_text(),before)
        flag.write_text(json.dumps({"drained":False,"task_id":None}));self.change("max_rust_checks=3");self.assertEqual(self.policy()["max_rust_checks"],3)
    def test_only_its_own_newest_copies_are_kept(self):
        history=self.file.parent/"history";history.mkdir();receipt=history/"install.json";receipt.write_text("{}")
        with patch.object(self.lifecycle,"SETTINGS_HISTORY",2):
            for n in(3,4,5,6):last=self.change("max_rust_checks=%d"%n)
        self.assertEqual(len(list(history.glob("settings-*.json"))),2);self.assertTrue(receipt.exists());self.assertTrue(Path(last["previous"]).exists())
    def test_refusals_leave_the_file_as_it_was(self):
        before=self.file.read_text()
        for change,why in(("max_rust_checks=99","max_rust_checks"),("mode=observe","restart"),("typo_key=1","Unknown"),("sidekick.host=other","restart"),
                          ("sidekick=default","one by one"),("max_rust_checks","KEY=VALUE"),("max_rust_checks.x=1","not a group")):
            with self.subTest(change),self.assertRaisesRegex(ValueError,why):self.change("max_phases=7",change)
            self.assertEqual(self.file.read_text(),before)
        self.lifecycle.os.geteuid.return_value=1000
        with self.assertRaises(PermissionError):self.change("max_phases=7")


class HelperTests(unittest.TestCase):
    def test_the_root_helper_takes_over_reserve_and_disk_limits_only(self):
        control=load("live_settings_control","resource_control.py")
        with tempfile.TemporaryDirectory()as folder:
            file=Path(folder)/"settings.json";file.write_text("{}")
            fresh={"scheduler":{"reserve_percent":20,"disk_min_free_bytes":7*1024**3,"mode":"observe"}}
            helper=control.Control({"instance":"development","service_dir":folder,"scheduler":{"mode":"enforce","reserve_percent":15}})
            cfg=types.SimpleNamespace(HELPER_KEYS=config.HELPER_KEYS,load=Mock(return_value=fresh))
            with patch.object(helper,"settings_module",return_value=cfg),patch.dict(os.environ,{"WEBAGENT_BUILD_CONFIG":str(file)}):
                helper.refresh();helper.refresh()
                self.assertEqual(helper.config["scheduler"],{"mode":"enforce","reserve_percent":20,"disk_min_free_bytes":7*1024**3});cfg.load.assert_called_once()
                file.write_text("{ }");cfg.load.side_effect=ValueError("bad")
                with patch.object(control.sys,"stderr",io.StringIO()):helper.refresh()
                self.assertEqual(helper.config["scheduler"]["reserve_percent"],20)


class CommandTests(unittest.TestCase):
    def test_the_command_prints_values_and_what_waits(self):
        buildctl=load("live_settings_buildctl","buildctl.py")
        answer={"settings":{"max_rust_checks":{"value":3,"applies":"live","default":2}},"report":{"restart":["port"],"between_jobs":["test_threads"]}}
        with patch.object(buildctl,"call",return_value=answer)as call,redirect_stdout(io.StringIO())as out:
            self.assertEqual(buildctl.show_settings(types.SimpleNamespace(set=[],apply=False,names=[])),0)
        call.assert_called_once_with("build_service_settings",{"action":"show"});text=out.getvalue()
        for part in("max_rust_checks","live","(default 2)","needs a broker restart: port","no job runs: test_threads"):self.assertIn(part,text)


class WaitForSidekickTests(sidekick_fixtures.Base):
    """The server is left to a compiling release: a Rust check waits for the sidekick, up to a limit."""
    def waiter(self,operation="build_deploy",compiling=lambda:True,answers=3,**settings):
        worker,folder=self.worker();holder=self.receipt(folder,operation)
        worker.config["scheduler"].update(settings);worker.runner.release_compiling=compiling;worker.resources=types.SimpleNamespace(rows={})
        replies=[{"decision":"busy","job_id":holder}]*answers+[{"decision":"accepted"}]
        worker.sidekick_json=lambda settings,*words,**kw:replies.pop(0);self.slept=[]
        self.enterContext(patch.object(executor.time,"sleep",self.slept.append))
        return worker,{"job_id":str(uuid.uuid4()),"operation":"check","lease_until":time.time()+100}
    def test_it_waits_behind_a_release_and_loses_none_of_its_own_time(self):
        worker,job=self.waiter();seen=[];worker.runner.resource_progress=lambda job:seen.append(copy.deepcopy(job.get("resource_waiting")))
        self.assertIsNotNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[15]*3)
        self.assertEqual((job["sidekick_wait_seconds"],job["admission_wait_seconds"]),(45,45));self.assertGreater(job["lease_until"],time.time()+95)
        self.assertEqual((seen[0]["reason"],seen[0]["owners"][0]["phase"]),("sidekick_busy_release_compiling","release"));self.assertNotIn("resource_waiting",job)
    def test_without_a_compiling_release_or_switched_off_it_runs_here_at_once(self):
        for changes in({"compiling":lambda:False},{"checks_wait_for_sidekick":False}):
            worker,job=self.waiter(**changes);self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[])
    def test_the_wait_is_limited_for_the_whole_check(self):
        worker,job=self.waiter(answers=50,checks_sidekick_wait_minutes=1)
        self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[15]*4)
        self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[15]*4)  # its next part does not wait again
    def test_it_stops_waiting_when_the_compile_ends_or_the_sidekick_is_switched_off_or_the_check_is_cancelled(self):
        looks=iter([True,False]);worker,job=self.waiter(compiling=lambda:next(looks));self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[15])
        worker,job=self.waiter();real=worker.sidekick;states=iter([real(job),None]);worker.sidekick=lambda *a:next(states)
        self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[15])
        worker,job=self.waiter();worker.runner.job_context.event=threading.Event();worker.runner.job_context.event.set()
        self.assertIsNone(worker.sidekick_for_check(job));self.assertEqual(self.slept,[])
    def test_a_release_counts_as_compiling_until_its_compile_has_finished(self):
        reader=host.Broker._release_compile_pending;job={"operation":"build_deploy","status":"running"}
        broker=types.SimpleNamespace(jobs={"a":job})
        self.assertTrue(reader(broker,started_too=True))
        job["active_phases"]=[{"phase":"compile_release"}];self.assertTrue(reader(broker,started_too=True));self.assertFalse(reader(broker))
        job["phase_timings"]=[{"phase":"compile_release"}];self.assertFalse(reader(broker,started_too=True))


if __name__=="__main__":unittest.main()
