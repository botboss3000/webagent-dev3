"""Deterministic pressure transitions plus protected-control negative contracts."""
import hashlib,importlib.util,tempfile,unittest,time,math
from pathlib import Path
def module(name):
    spec=importlib.util.spec_from_file_location(name,Path(__file__).resolve().parents[1]/"build-service"/(name+".py"))
    result=importlib.util.module_from_spec(spec);spec.loader.exec_module(result);return result
m=module("resources");control=module("resource_control")
G=1024**3
class Fake:
    """Model kernel acknowledgments independently of scheduler decisions."""
    def __init__(self):self.calls=[];self.memory=G;self.swap=0;self.frozen=False
    def resource_request(self,value):
        self.calls.append(value);operation=value["operation"]
        if operation=="initialize":return{}
        if operation=="freeze":self.frozen=True
        if operation=="thaw":self.frozen=False
        if operation=="reclaim":self.memory-=min(value["bytes"],self.memory);self.swap+=value["bytes"]
        return {"container_id":"container","frozen":self.frozen,"memory":self.memory,"peak_memory":G,"swap":self.swap,"cpu_usec":10,"pids":1}
class ResourceTests(unittest.TestCase):
    def test_host_sample_reports_root_disk_use(self):
        from collections import namedtuple
        from unittest.mock import patch
        Usage=namedtuple("Usage","total used free")
        with patch.object(m.shutil,"disk_usage",return_value=Usage(100,59,41)):
            self.assertEqual(m.host_sample()["disk_percent"],59)
        with patch.object(m.shutil,"disk_usage",side_effect=OSError("gone")):
            self.assertIsNone(m.host_sample()["disk_percent"])
    def setUp(self):
        self.root=tempfile.TemporaryDirectory();self.time=100;self.sample={"available":5*G,"total":7*G,"swap_free":10*G,"swap_total":12*G,"pressure":{"cpu":0,"memory":0,"io":0}}
        self.runner=Fake();self.scheduler=m.Resources(self.root.name,self.runner,{"mode":"enforce"},lambda:self.time,lambda:dict(self.sample))
    def tearDown(self):self.scheduler.close();self.root.cleanup()
    def phase(self,name="one",phase="compile_release"):
        self.scheduler.enter(name,{"job_id":"job","lease_until":time.time()+60},phase,"engine-release","plugin")
        self.scheduler.attached(name,"container")
    def test_live_cpu_policy_rebalances_preserves_pause_and_rejects_stale(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=4):
            self.phase();before=self.scheduler.resource_policy()
            policy={**before["values"],"cpu_budget_millis":2000,"cpu_priority":"broker"}
            with self.assertRaisesRegex(ValueError,"revision"):self.scheduler.adopt_resource_policy(policy,"stale")
            applied=self.scheduler.adopt_resource_policy(policy,before["sha256"])
            self.assertEqual(self.scheduler.rows["one"]["cpu_millis"],2000)
            self.sample["pressure"]["cpu"]=90;self.scheduler.tick()
            self.assertEqual(self.scheduler.cpu_budget,2);self.assertEqual(self.scheduler.cpu_decision["reason"],"broker_priority")
            self.assertEqual(self.scheduler.snapshot()["resource_policy"]["sha256"],applied["sha256"])
            self.scheduler.act("one","freeze");self.runner.calls=[]
            self.scheduler.adopt_resource_policy(policy,applied["sha256"])
            self.assertFalse(any(c["operation"]in {"cpu","thaw"}for c in self.runner.calls))
            reopened=m.Resources(self.root.name,self.runner,policy,lambda:self.time,lambda:dict(self.sample))
            self.assertEqual(reopened.resource_policy()["sha256"],applied["sha256"])
            self.assertEqual(reopened.rows["one"]["state"],"recovery_required");reopened.close()

    def test_phase_weights_and_floors_come_from_policy(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.scheduler.policy.update(cpu_budget_millis=10000,cpu_priority="broker",cpu_phase_weights={"test":2},
                                         cpu_floor_millis={"test":1000,"default":100})
            self.scheduler.cpu_budget=10
            self.phase("release","compile_release")
            # A second running phase beside it, as the full suite runs beside the release compile.
            self.scheduler.rows["suite"]={**self.scheduler.rows["release"],"phase":"test"}
            self.scheduler.rebalance_cpu()
            # 10 cores less the floors (1.0 + 0.1) split 2:1 between the suite and the release compile.
            self.assertEqual((self.scheduler.rows["suite"]["cpu_millis"],self.scheduler.rows["release"]["cpu_millis"]),(1000+5933,100+2966))
            self.assertEqual(self.scheduler.cpu_floor("plugin_compile"),100)

    def test_rebalance_skips_a_phase_that_already_exited(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=4):
            self.phase("package","compile_release")
            # A short test phase beside it whose container has already exited.
            self.scheduler.rows["short"]={**self.scheduler.rows["package"],"phase":"test"}
            real=self.runner.resource_request
            def exited(value):
                if value["operation"]=="cpu"and value["container"]=="short":
                    raise RuntimeError("Protected resource operation cpu failed: ValueError: Build container not running")
                return real(value)
            with patch.object(self.runner,"resource_request",side_effect=exited):
                self.scheduler.rebalance_cpu()
            self.assertIn("cpu_millis",self.scheduler.rows["package"])
            with patch.object(self.runner,"resource_request",side_effect=RuntimeError("lost acknowledgment")):
                with self.assertRaises(RuntimeError):self.scheduler.rebalance_cpu()

    def test_cpu_policy_failure_can_reconcile_and_floors_cannot_be_removed(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=4):
            self.phase();before=self.scheduler.resource_policy();policy={**before["values"],"cpu_budget_millis":2000}
            with patch.object(self.runner,"resource_request",side_effect=RuntimeError("lost acknowledgment")):
                with self.assertRaises(RuntimeError):self.scheduler.adopt_resource_policy(policy,before["sha256"])
            self.scheduler.adopt_resource_policy(policy,before["sha256"])
            self.assertEqual(self.scheduler.rows["one"]["cpu_millis"],2000)
            self.scheduler.host["available"]=10*G
            self.scheduler.rows["one"]["phase"]="test"
            self.scheduler.enter("two",{"job_id":"other"},"test","independent-test","test",timeout=.1)
            self.scheduler.attached("two","container")
            current=self.scheduler.resource_policy()
            with self.assertRaisesRegex(ValueError,"floors"):self.scheduler.adopt_resource_policy({**current["values"],"cpu_budget_millis":1000},current["sha256"])
            self.assertEqual(self.scheduler.resource_policy()["sha256"],current["sha256"])

    def test_concurrent_policy_updates_have_one_revision_winner(self):
        from concurrent.futures import ThreadPoolExecutor
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=4):
            before=self.scheduler.resource_policy()
            def update(budget):
                try:return self.scheduler.adopt_resource_policy({**before["values"],"cpu_budget_millis":budget},before["sha256"])["values"]["cpu_budget_millis"]
                except ValueError:return "stale"
            with ThreadPoolExecutor(max_workers=2)as pool:results=list(pool.map(update,[1000,2000]))
            self.assertEqual(results.count("stale"),1)
            self.assertIn(self.scheduler.resource_policy()["values"]["cpu_budget_millis"],results)

    def test_enforced_cap_bounds_admission_without_changing_reserve(self):
        cap=4026531840;self.scheduler.host["available"]=cap+self.scheduler.reserve()+1024
        reserve=self.scheduler.reserve();self.scheduler.enter("capped",{"job_id":"job"},"compile_test","cold-profile","engine",timeout=.01,hard_cap=cap)
        self.assertEqual(self.scheduler.rows["capped"]["estimate"],cap);self.assertEqual(self.scheduler.reserve(),reserve)
        with self.assertRaisesRegex(ValueError,"cap"):self.scheduler.enter("bad",{"job_id":"job"},"test","runtime","test",hard_cap=cap)
        self.scheduler.rows["capped"]["state"]="finished"
    def test_package_cap_keeps_measured_profile_and_reserve(self):
        cap=4026531840;profile="buildkit:v0.25.1:role-context-v2:api";self.scheduler.profiles[profile]=[3815112704]
        reserve=self.scheduler.reserve();self.scheduler.host["available"]=cap+reserve+1024
        self.scheduler.enter("package",{"job_id":"job"},"package",profile,"package",timeout=.01,hard_cap=cap)
        self.assertEqual(self.scheduler.rows["package"]["estimate"],cap);self.assertEqual(self.scheduler.profiles[profile],[3815112704]);self.assertEqual(self.scheduler.reserve(),reserve)
        self.scheduler.rows["package"]["state"]="finished"
    def test_test_profiles_migrate_by_phase_without_losing_history(self):
        self.scheduler.profile_migrations={};self.scheduler.profiles={"engine:rust1.90:test":[3*G,G]}
        self.scheduler.rows={"compiler":{"profile":"engine:rust1.90:test","phase":"compile_test","state":"finished","metrics":{"peak_memory":3*G}},"runtime":{"profile":"engine:rust1.90:test","phase":"test","state":"finished","metrics":{"peak_memory":G}},"cancelled":{"profile":"engine:rust1.90:test","phase":"test","state":"failed","metrics":{"peak_memory":4*G}}}
        self.scheduler.migrate_test_profiles();self.scheduler.persist()
        self.assertEqual(self.scheduler.profiles["engine:rust1.90:test"],[G]);self.assertEqual(self.scheduler.profiles["engine:rust1.90:compile_test"],[3*G]);self.assertEqual(self.scheduler.profiles["legacy:engine:rust1.90:test:mixed"],[3*G,G]);self.assertEqual(self.scheduler.rows["compiler"]["original_profile"],"engine:rust1.90:test")
        self.scheduler.migrate_test_profiles();self.assertEqual(self.scheduler.profiles["engine:rust1.90:compile_test"],[3*G])
    def test_waiting_progress_is_durable_and_admission_has_deadline(self):
        import json
        self.scheduler.host["available"]=G;job={"job_id":"job","lease_until":time.time()+60};path=Path(self.root.name)/"job.json";samples=[]
        def progress(value):
            samples.append(dict(value));path.write_text(json.dumps(value))
        self.runner.resource_progress=progress
        with self.assertRaisesRegex(TimeoutError,"admission"):self.scheduler.enter("one",job,"compile_test","engine:rust1.90:check","engine",timeout=.02)
        self.assertEqual(samples[0]["resource_waiting"]["phase"],"compile_test");self.assertNotIn("resource_waiting",json.loads(path.read_bytes()));self.assertEqual(self.scheduler.rows,{})
    def test_diagnostic_check_peak_calibrates_only_completed_recipe(self):
        self.phase(phase="compile_test");self.scheduler.tick();self.scheduler.finish("one",False,diagnostic_complete=True)
        self.assertEqual(self.scheduler.estimate("engine-release","engine"),math.ceil(G*1.2))
        for text in ["error: could not compile SIGKILL","error: could not compile out of memory","error: could not compile timeout","partial error:"]:
            self.assertFalse(self.scheduler.diagnostic_check(text))
        self.assertTrue(self.scheduler.diagnostic_check("error[E0308]: type mismatch; could not compile package"))
    def test_matching_durable_failed_diagnostic_receipt_restores_estimate(self):
        import json,uuid
        identity=str(uuid.uuid4());row={"job_id":identity,"phase":"compile_test","profile":"engine:rust1.90:check","state":"failed","metrics":{"peak_memory":2*G}}
        self.scheduler.rows["failed"]=row;self.scheduler.persist();(Path(self.root.name)/(identity+".json")).write_text(json.dumps({"status":"failed","log":"error[E0308]: mismatch; could not compile package"}))
        reopened=m.Resources(self.root.name,self.runner,{"mode":"enforce"},lambda:self.time,lambda:dict(self.sample))
        self.assertEqual(reopened.estimate("engine:rust1.90:check","engine"),math.ceil(2*G*1.2));reopened.close()
    def test_manual_pause_retries_and_waits_for_explicit_resume(self):
        """An operator pause stays parked despite spare headroom and survives exact-request retries."""
        self.phase();job={"job_id":"job","status":"running","lease_until":time.time()+60}
        args={"action":"pause","phase_id":hashlib.sha256(b"one").hexdigest(),"expected_revision":0,"request_id":"manual-pause-fixture"}
        paused=self.scheduler.control(job,args)
        self.assertEqual(self.scheduler.control(job,args),paused)
        self.scheduler.tick();self.time+=30;self.scheduler.tick();self.assertTrue(self.runner.frozen)
        self.assertEqual(self.scheduler.snapshot()["phases"][args["phase_id"]]["state"],"parked")
        resume={**args,"action":"resume","expected_revision":paused["revision"],"request_id":"manual-resume-fixture"}
        self.scheduler.control(job,resume);self.assertFalse(self.runner.frozen)

    def test_unconfirmed_thaw_blocks_admission_until_explicit_resume(self):
        """A lost thaw acknowledgment cannot leave unaccounted compiler growth eligible for more work."""
        self.phase();self.scheduler.act("one","freeze");self.runner.frozen=False
        self.scheduler.tick()
        row=self.scheduler.rows["one"]
        self.assertEqual(row["state"],"waiting_intervention")
        self.assertFalse(self.scheduler.can_admit(64*1024**2))
        self.time+=30;self.scheduler.tick()
        self.assertEqual(row["state"],"waiting_intervention")
        job={"job_id":"job","status":"running","lease_until":time.time()+60}
        self.scheduler.control(job,{"action":"resume","phase_id":hashlib.sha256(b"one").hexdigest(),
            "expected_revision":row["revision"],"request_id":"reconcile-thaw-fixture"})
        self.assertEqual(row["state"],"running")

    def test_control_rejects_stale_revision_and_revocation(self):
        """Phase IDs do not grant effects; live authority and exact resource revisions remain required."""
        self.phase();job={"job_id":"job","status":"running","lease_until":time.time()+60}
        args={"action":"pause","phase_id":hashlib.sha256(b"one").hexdigest(),"expected_revision":99,"request_id":"stale-control-fixture"}
        with self.assertRaisesRegex(ValueError,"phase changed"):self.scheduler.control(job,args)
        with self.assertRaises(PermissionError):self.scheduler.control({**job,"revoked":True},{**args,"expected_revision":0})
        self.assertFalse(self.runner.frozen)

    def test_unrelated_phases_admit_against_remaining_peak(self):
        self.phase();self.assertTrue(self.scheduler.can_admit(G));self.assertFalse(self.scheduler.can_admit(4*G))
    def test_pause_acknowledgment_and_frozen_timeout_accounting(self):
        self.phase();self.scheduler.act("one","freeze");self.time+=30
        self.assertEqual(self.scheduler.elapsed_pause("one"),30);self.scheduler.act("one","thaw");self.time+=10;self.assertEqual(self.scheduler.elapsed_pause("one"),30)
    def test_tests_cannot_be_parked(self):
        self.phase(phase="test")
        with self.assertRaises(ValueError):self.scheduler.act("one","freeze")
        self.assertFalse(any(c["operation"]=="freeze"for c in self.runner.calls))
    def test_insufficient_reclaim_waits_without_restart(self):
        self.phase();self.sample["available"]=100*1024**2;self.scheduler.tick()
        self.assertEqual(self.scheduler.rows["one"]["state"],"waiting_intervention")
        self.assertFalse(self.scheduler.can_admit(64*1024**2));self.assertTrue(self.runner.frozen)
        self.assertFalse(any(c["operation"]in {"restart","kill"}for c in self.runner.calls))
    def test_resume_requires_stable_headroom(self):
        self.phase();self.scheduler.act("one","freeze");self.scheduler.tick();self.time+=19;self.scheduler.tick();self.assertTrue(self.runner.frozen)
        self.time+=1;self.scheduler.tick();self.assertFalse(self.runner.frozen)
    def test_revoked_job_not_admitted_with_spare_memory(self):
        with self.assertRaises(PermissionError):self.scheduler.enter("one",{"job_id":"job","revoked":True},"compile_release","engine","engine")
    def test_success_records_actual_peak_not_estimate(self):
        self.phase();self.scheduler.tick();self.scheduler.finish("one",True)
        self.assertEqual(self.scheduler.profiles["engine-release"],[G]);self.assertEqual(self.scheduler.estimate("engine-release","engine"),math.ceil(G*1.2))
    def test_restart_requires_reconciliation_and_does_not_thaw(self):
        self.phase();self.scheduler.act("one","freeze");self.scheduler.persist()
        second=m.Resources(self.root.name,self.runner,{"mode":"enforce"},lambda:self.time,lambda:dict(self.sample))
        self.assertEqual(second.rows["one"]["state"],"recovery_required");self.assertFalse(second.can_admit(1));self.assertTrue(self.runner.frozen);second.close()
    def orphan(self):
        """A cancel during container creation: finish_phase records the phase with no identity."""
        from types import SimpleNamespace
        self.scheduler.enter("dep",{"job_id":"cancelled-job","lease_until":time.time()+60},"compile_release","engine-release","plugin",timeout=1)
        module("executor").Executor.finish_phase(SimpleNamespace(runner=self.runner,resources=self.scheduler),"dep",None,False)
        self.assertEqual(self.scheduler.rows["dep"]["state"],"recovery_required")
        return {"job_id":"cancelled-job","status":"cancelled"}
    def test_cancel_during_container_creation_cleans_up_and_admits_next_job(self):
        removed=[];self.runner.cleanup_phase=removed.append
        job=self.orphan()
        self.assertEqual(self.scheduler.reconcile_stopped({**job,"effects_started":True}),[])
        self.assertEqual(self.scheduler.reconcile_stopped(job),["dep"]);self.assertEqual(removed,["dep"])
        self.assertEqual(self.scheduler.rows["dep"]["state"],"failed")
        self.scheduler.enter("next",{"job_id":"next-job","lease_until":time.time()+60},"compile_release","plugin-other","plugin",timeout=1)
        self.assertEqual(self.scheduler.rows["next"]["state"],"admitted")
    def test_requeued_check_is_not_blocked_by_its_own_dead_row(self):
        # Issue 325: a broker restart fenced the check's ui-browser row, then requeued the same job id.
        job=self.orphan()
        self.assertEqual(self.scheduler.release_dead(job["job_id"],"requeued"),["dep"])
        self.assertEqual(self.scheduler.rows["dep"]["state"],"failed")
        self.scheduler.enter("again",{"job_id":job["job_id"],"lease_until":time.time()+60},"compile_release","plugin-other","plugin",timeout=1)
        self.assertEqual(self.scheduler.rows["again"]["state"],"admitted")
    def test_unconfirmed_identity_still_blocks_and_is_named(self):
        def refuse(name):raise PermissionError("Compiler recovery identity unavailable")
        self.runner.cleanup_phase=refuse;samples=[]
        self.runner.resource_progress=lambda value:samples.append(dict(value.get("resource_waiting")or{}))
        job=self.orphan()
        self.assertEqual(self.scheduler.reconcile_stopped(job),[])
        self.assertEqual(self.scheduler.rows["dep"]["state"],"recovery_required")
        with self.assertRaisesRegex(TimeoutError,"unresolved_phase"):
            self.scheduler.enter("next",{"job_id":"next-job","lease_until":time.time()+60},"compile_release","plugin-other","plugin",timeout=.05)
        waits=[value for value in samples if value]
        self.assertEqual(waits[0]["reason"],"unresolved_phase")
        self.assertEqual(waits[0]["owners"],[{"job_id":"cancelled-job","phase":"compile_release","state":"recovery_required"}])
    def test_cpu_pressure_changes_allocation_without_freezing(self):
        self.phase();self.sample["pressure"]["cpu"]=80;self.scheduler.tick()
        self.assertTrue(any(c["operation"]=="cpu"for c in self.runner.calls));self.assertFalse(self.runner.frozen)
class ControlTests(unittest.TestCase):
    def test_unrelated_names_rejected_before_docker_inspection(self):
        c=control.Control({"instance":"development"})
        for name in ["webagent","webagent-dev-v2","webagent-dev-v3","../../system.slice"]:
            with self.assertRaises(PermissionError):c.resolve(name)
    def test_build_slices_get_the_low_processor_weight_on_every_ancestor(self):
        from unittest.mock import patch
        c=control.Control({"instance":"development"})
        with patch.object(control.subprocess,"run")as run:
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":20}}})
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":20}}})
        self.assertEqual([["systemctl","set-property","--runtime",name,"CPUWeight=20"]for name in
                          ("webagent.slice","webagent-build.slice","webagent-build-development.slice")],[call.args[0]for call in run.call_args_list])
        with patch.object(control.subprocess,"run")as run:
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":20}}})
            self.assertEqual(0,run.call_count)
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":50}}})
            self.assertEqual(3,run.call_count)
            with self.assertRaises(ValueError):c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":0}}})
    def test_build_slices_get_the_lowest_disk_weight_with_iocost_on(self):
        import tempfile
        from unittest.mock import patch
        c=control.Control({"instance":"development","state_root":"/srv/jobs"})
        names=("webagent.slice","webagent-build.slice","webagent-build-development.slice")
        with patch.object(control,"state_disk",return_value="259:0"),patch.object(control,"enable_iocost",return_value="enabled 259:0")as iocost,patch.object(control.subprocess,"run")as run:
            c.weigh_build_io({})
            c.weigh_build_io({"container_capacity":{"builds":{"io_weight":1}}})
        iocost.assert_called_once_with("259:0");self.assertEqual("enabled 259:0",c.iocost)
        self.assertEqual([["systemctl","set-property","--runtime",name,"IOWeight=1"]for name in names],[call.args[0]for call in run.call_args_list])
        with patch.object(control,"enable_iocost")as iocost,patch.object(control.subprocess,"run")as run:
            c.weigh_build_io({"container_capacity":{"builds":{"io_weight":None}}})
            self.assertEqual((0,0),(run.call_count,iocost.call_count))
            with self.assertRaises(ValueError):c.weigh_build_io({"container_capacity":{"builds":{"io_weight":0}}})
        # iocost: only a MAJ:MIN disk; written once; an unwritable file never raises.
        with tempfile.TemporaryDirectory()as root:
            qos=Path(root)/"io.cost.qos";qos.write_text("")
            self.assertEqual("enabled 259:0",control.enable_iocost("259:0",qos));self.assertEqual("259:0 enable=1\n",qos.read_text())
            qos.write_text("259:0 enable=1 ctrl=auto rpct=0.00\n");self.assertEqual("on 259:0",control.enable_iocost("259:0",qos))
            self.assertEqual("no single disk",control.enable_iocost(None,qos));self.assertEqual("no single disk",control.enable_iocost("x; rm",qos))
            self.assertTrue(control.enable_iocost("259:0",Path(root)/"missing"/"qos").startswith("unavailable"))
            # LV -> dm-crypt -> partition -> whole disk; a layer over two devices has no single disk.
            base=Path(root)/"sys";disk=base/"nvme0n1";part=disk/"nvme0n1p3";crypt=base/"dm-0";lv=base/"dm-1";raid=base/"md0"
            for d in (part,crypt/"slaves",lv/"slaves",raid/"slaves"):d.mkdir(parents=True)
            (part/"partition").write_text("3");(crypt/"slaves"/"nvme0n1p3").symlink_to(part);(lv/"slaves"/"dm-0").symlink_to(crypt)
            (raid/"slaves"/"a").symlink_to(crypt);(raid/"slaves"/"b").symlink_to(part)
            self.assertEqual(disk.resolve(),control.whole_disk(lv));self.assertIsNone(control.whole_disk(raid))
    def test_build_slices_yield_fully_to_the_app_by_default(self):
        # Stream D1: with no setting the build slices get CPUWeight=idle (cgroup cpu.idle) on every
        # ancestor; a number switches back to an ordinary weight; any other text is refused.
        from unittest.mock import patch
        c=control.Control({"instance":"development"})
        names=("webagent.slice","webagent-build.slice","webagent-build-development.slice")
        with patch.object(control.subprocess,"run")as run:
            c.weigh_build_slices({})
        self.assertEqual([["systemctl","set-property","--runtime",name,"CPUWeight=idle"]for name in names],[call.args[0]for call in run.call_args_list])
        with patch.object(control.subprocess,"run")as run:
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":"idle"}}})
            self.assertEqual(0,run.call_count)
            c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":20}}})
            self.assertEqual([["systemctl","set-property","--runtime",name,"CPUWeight=20"]for name in names],[call.args[0]for call in run.call_args_list])
            for bad in ("Idle","",None,True,20.5):
                with self.assertRaises(ValueError,msg=repr(bad)):c.weigh_build_slices({"container_capacity":{"builds":{"cpu_weight":bad}}})


class DeadlineCPUAdmissionTests(unittest.TestCase):
 setUp=ResourceTests.setUp
 tearDown=ResourceTests.tearDown
 def add(self,name,phase):
  self.scheduler.enter(name,{"job_id":name},phase,"profile-"+name,"test",timeout=.05)
  self.scheduler.attached(name,"container")
 def test_pressure_keeps_test_floor_and_bounded_total(self):
  from unittest.mock import patch
  with patch.object(m.os,"cpu_count",return_value=4):
   self.scheduler.host["available"]=20*G;self.scheduler.host["total"]=24*G
   self.sample.update(available=20*G,total=24*G);self.sample["pressure"]["cpu"]=90
   self.add("test","test");self.add("browser","ui_test");self.add("compiler","compile_release")
   self.scheduler.cpu_budget=.5
   for _ in range(3):self.time+=6;self.scheduler.tick()
   rows=self.scheduler.rows
   self.assertGreaterEqual(rows["test"]["cpu_millis"],1000);self.assertGreaterEqual(rows["browser"]["cpu_millis"],1000)
   self.assertLessEqual(sum(r["cpu_millis"]for r in rows.values()),3000)
   self.assertGreaterEqual(rows["compiler"]["cpu_millis"],100)
   self.assertTrue(rows["test"]["cpu_history"]);self.assertNotIn("manual_pause",rows["test"])
 def test_cpu_admission_reports_wait_and_cancels_without_row(self):
  from unittest.mock import patch
  with patch.object(m.os,"cpu_count",return_value=2):
   self.add("existing","test");job={"job_id":"waiting"}
   with self.assertRaisesRegex(TimeoutError,"deadline_test_cpu_budget"):
    self.scheduler.enter("new",job,"ui_test","browser","ui_test",timeout=.02)
   self.assertEqual(job["last_resource_wait"]["resource"],"host_cpu");self.assertNotIn("new",self.scheduler.rows)
   job={"job_id":"cancelled","revoked":True}
   with self.assertRaises(PermissionError):self.scheduler.enter("cancelled",job,"test","tests","test",timeout=.01)
   self.assertNotIn("cancelled",self.scheduler.rows)
 def test_floor_is_applied_before_workload_and_failure_is_not_running(self):
  self.add("test","test")
  self.assertEqual(self.scheduler.rows["test"]["cpu_millis"],1000)
  self.assertEqual([c["cpu_millis"]for c in self.runner.calls if c["operation"]=="cpu"][0],1000)
  self.scheduler.finish("test",True)
  self.scheduler.enter("bad",{"job_id":"bad"},"test","bad","test")
  original=self.runner.resource_request
  def reject(value):
   if value["operation"]=="cpu":raise RuntimeError("helper failed")
   return original(value)
  self.runner.resource_request=reject
  with self.assertRaisesRegex(RuntimeError,"helper failed"):self.scheduler.attached("bad","container")
  self.assertEqual(self.scheduler.rows["bad"]["state"],"admitted")
 def test_cpu_diagnostics_read_kernel_quota_and_throttle_counters(self):
  group=Path(self.root.name)/"cgroup";group.mkdir()
  values={"cpu.stat":"usage_usec 1234\nnr_periods 8\nnr_throttled 3\nthrottled_usec 900\n","cpu.max":"100000 100000","cgroup.events":"frozen 0\n","io.stat":"","memory.events":"oom 0\noom_kill 0\n","memory.max":"max","memory.swap.max":"max"}
  for name,value in values.items():(group/name).write_text(value)
  stats=control.Control.stats(group)
  self.assertEqual(stats["cpu_limit_millis"],1000);self.assertEqual(stats["cpu_throttled_usec"],900);self.assertEqual(stats["cpu_throttled_periods"],3)
  (group/"cpu.max").write_text("max 100000");self.assertIsNone(control.Control.stats(group)["cpu_limit_millis"])


class CPUHeadroomTests(unittest.TestCase):
    """Exercise the real governor with quota pressure and independently measured CPU intervals."""
    def setUp(self):
        from unittest.mock import patch
        self.cpu_patch=patch.object(m.os,"cpu_count",return_value=4);self.cpu_patch.start()
        self.root=tempfile.TemporaryDirectory();self.time=100
        self.sample={"available":20*G,"total":24*G,"swap_free":0,"swap_total":0,
                     "pressure":{"cpu":90,"memory":0,"io":0},"cpu":{"count":4,"ticks":[100]*8}}
        self.runner=Fake();self.scheduler=m.Resources(self.root.name,self.runner,{"mode":"enforce"},lambda:self.time,lambda:dict(self.sample))
        self.scheduler.last_cpu_recovery=self.time
    def tearDown(self):
        self.scheduler.close();self.root.cleanup();self.cpu_patch.stop()
    def step(self,execution=50,idle=350,iowait=0,steal=0,seconds=5):
        ticks=self.sample["cpu"]["ticks"]
        for index,amount in [(0,execution),(3,idle),(4,iowait),(7,steal)]:ticks[index]+=amount
        self.time+=seconds;self.scheduler.tick()
    def test_own_quota_pressure_with_spare_cpu_does_not_ratchet_down_and_recovers(self):
        self.scheduler.cpu_budget=.5
        for _ in range(3):self.step()
        self.assertEqual(self.scheduler.cpu_budget,.5)
        for _ in range(17):self.step()
        self.assertEqual(self.scheduler.cpu_budget,3)
        self.assertEqual(self.scheduler.cpu_decision["reason"],"spare_cpu_recovery")
        self.assertAlmostEqual(self.scheduler.cpu_decision["available_cores"],3.5)
        self.assertEqual(self.sample["pressure"]["cpu"],90)
    def test_real_execution_pressure_reduces_once_then_stops_with_headroom(self):
        self.step(execution=350,idle=50)
        self.assertEqual(self.scheduler.cpu_budget,2.5)
        self.assertEqual(self.scheduler.cpu_decision["reason"],"execution_pressure")
        for _ in range(3):self.step(execution=290,idle=110)
        self.assertEqual(self.scheduler.cpu_budget,2.5)
        self.step(execution=290,idle=110)
        self.assertEqual(self.scheduler.cpu_budget,3)
    def test_stolen_cpu_consumes_headroom_but_iowait_is_not_execution(self):
        self.step(execution=100,idle=50,steal=250)
        self.assertEqual(self.scheduler.cpu_budget,2.5)
        self.assertAlmostEqual(self.scheduler.cpu_decision["steal_cores"],2.5)
        for _ in range(4):self.step(execution=50,idle=0,iowait=350)
        self.assertEqual(self.scheduler.cpu_budget,3)
        self.assertAlmostEqual(self.scheduler.cpu_decision["iowait_cores"],3.5)
    def test_exact_reserved_core_boundary_and_low_psi_do_not_reduce(self):
        self.step(execution=300,idle=100)
        self.assertEqual(self.scheduler.cpu_budget,3)
        self.sample["pressure"]["cpu"]=0
        self.step(execution=400,idle=0)
        self.assertEqual(self.scheduler.cpu_budget,3)
        self.assertEqual(self.scheduler.cpu_decision["reason"],"execution_busy")
    def test_missing_reset_zero_and_inconsistent_counters_hold_budget(self):
        valid={"count":4,"ticks":[100]*8}
        invalid=[None,{}, {"count":4,"ticks":[100]*7},{"count":True,"ticks":[100]*8},
                 {"count":3,"ticks":[200]*8},{"count":4,"ticks":[100]*8},
                 {"count":4,"ticks":[200,99,200,200,200,200,200,200]},
                 {"count":4,"ticks":[-1]*8},{"count":4,"ticks":[True]*8}]
        for current in invalid:
            for budget in (.5,3):
                with self.subTest(current=current,budget=budget):
                    self.scheduler.previous_cpu={"count":4,"ticks":list(valid["ticks"])}
                    self.sample["cpu"]=current;self.scheduler.cpu_budget=budget
                    self.scheduler.last_cpu_recovery=0;self.time+=5;self.scheduler.tick()
                    self.assertEqual(self.scheduler.cpu_budget,budget)
                    self.assertEqual(self.scheduler.cpu_decision["reason"],"counters_unavailable")
    def test_missing_interval_needs_a_fresh_baseline_before_recovery(self):
        self.scheduler.cpu_budget=.5;self.scheduler.last_cpu_recovery=0
        self.sample.pop("cpu");self.time+=5;self.scheduler.tick()
        self.sample["cpu"]={"count":4,"ticks":[100]*8};self.time+=5;self.scheduler.tick()
        self.assertEqual(self.scheduler.cpu_budget,.5)
        self.step();self.assertEqual(self.scheduler.cpu_budget,1)
    def test_subdecision_samples_do_not_shorten_the_execution_interval(self):
        self.scheduler.last_cpu_adjust=self.time
        self.sample["cpu"]["ticks"][0]+=350;self.sample["cpu"]["ticks"][3]+=50
        self.time+=1;self.scheduler.tick()
        self.assertEqual(self.scheduler.cpu_budget,3)
        self.assertEqual(self.scheduler.previous_cpu["ticks"],[100]*8)
        self.time+=4;self.scheduler.tick();self.assertEqual(self.scheduler.cpu_budget,2.5)
    def test_counter_parser_ignores_guest_columns_and_missing_counters_are_unknown(self):
        from unittest.mock import patch
        def read(path):
            if str(path)=="/proc/meminfo":return "MemAvailable: 1000 kB\nMemTotal: 2000 kB\n"
            if str(path)=="/proc/stat":return "cpu 1 2 3 4 5 6 7 8 9000 8000\ncpu0 0 0 0 0\n"
            raise OSError("Optional pressure fixture unavailable")
        with patch.object(m.Path,"read_text",read):
            sample=m.host_sample()
        self.assertEqual(sample["cpu"],{"count":4,"ticks":[1,2,3,4,5,6,7,8]})
        def missing(path):
            if str(path)=="/proc/meminfo":return "MemAvailable: 1000 kB\nMemTotal: 2000 kB\n"
            raise OSError("Unavailable")
        with patch.object(m.Path,"read_text",missing):self.assertIsNone(m.host_sample()["cpu"])
    def test_phase_floors_weights_and_three_core_cap_are_preserved(self):
        for name,phase in [("test","test"),("browser","ui_test"),("compiler","compile_release")]:
            self.scheduler.enter(name,{"job_id":name},phase,"cpu-fixture-"+name,"test",timeout=.05)
            self.scheduler.attached(name,"container")
        self.step(execution=350,idle=50)
        rows=self.scheduler.rows
        self.assertGreaterEqual(rows["test"]["cpu_millis"],1000)
        self.assertGreaterEqual(rows["browser"]["cpu_millis"],1000)
        self.assertGreaterEqual(rows["compiler"]["cpu_millis"],100)
        self.assertLessEqual(sum(row["cpu_millis"]for row in rows.values()),3000)
        self.assertFalse(self.runner.frozen)
        import json
        saved=json.loads(self.scheduler.path.read_text())
        self.assertEqual(saved["cpu_decision"]["reason"],"execution_pressure")
        self.assertEqual(saved["cpu_decision"]["budget_after"],2.5)
