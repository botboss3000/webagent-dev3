"""Scheduler admission and CPU rebalance failures seen on 12-18 (releases 578891ac and check f0a90617)."""
import importlib.util,tempfile,threading,time,unittest
from pathlib import Path
from unittest.mock import patch
def module(name):
    spec=importlib.util.spec_from_file_location(name,Path(__file__).resolve().parents[1]/"build-service"/(name+".py"))
    result=importlib.util.module_from_spec(spec);spec.loader.exec_module(result);return result
m=module("resources")
G=1024**3
class Fake:
    """Acknowledge every protected resource request with a fixed running container."""
    def __init__(self):self.calls=[]
    def resource_request(self,value):
        self.calls.append(value)
        if value["operation"]=="initialize":return{}
        return {"container_id":"container","frozen":False,"memory":G,"peak_memory":G,"swap":0,"cpu_usec":10,"pids":1}
class AdmissionTests(unittest.TestCase):
    def setUp(self):
        self.root=tempfile.TemporaryDirectory();self.time=100
        self.sample={"available":5*G,"total":7*G,"swap_free":10*G,"swap_total":12*G,"pressure":{"cpu":0,"memory":0,"io":0}}
        self.runner=Fake();self.scheduler=m.Resources(self.root.name,self.runner,{"mode":"enforce"},lambda:self.time,lambda:dict(self.sample))
    def tearDown(self):self.scheduler.close();self.root.cleanup()
    def add(self,name,phase,kind="test"):
        self.scheduler.enter(name,{"job_id":name,"lease_until":time.time()+60},phase,"profile-"+name,kind,timeout=1)
        self.scheduler.attached(name,"container")

    def test_rebalance_skips_another_phases_removed_container_but_not_its_own(self):
        """Release 578891ac failed when a CPU rebalance hit another job's exited and removed (--rm) container."""
        with patch.object(m.os,"cpu_count",return_value=4):
            self.add("package","compile_release","plugin")
            self.scheduler.rows["short"]={**self.scheduler.rows["package"],"phase":"test"}
            real=self.runner.resource_request
            def removed(value):
                if value["operation"]=="cpu"and value["container"]=="short":
                    raise RuntimeError("Protected resource operation cpu failed: ValueError: Scheduler container unavailable")
                return real(value)
            with patch.object(self.runner,"resource_request",side_effect=removed):
                self.scheduler.rebalance_cpu()
                self.assertIn("cpu_millis",self.scheduler.rows["package"])
                self.scheduler.rebalance_cpu(own="package")
                # The caller's own container missing is still a failure.
                with self.assertRaises(RuntimeError):self.scheduler.rebalance_cpu(own="short")

    def test_rebalance_survives_a_cgroup_that_vanished_mid_write(self):
        """Release aba506b0 (12-20) failed after 23 min: another job's container exited between the helper's lookup
        and its cpu.max write (FileNotFoundError). Another job's: skipped. The caller's own: retried once, then raised."""
        gone="Protected resource operation cpu failed: FileNotFoundError: [Errno 2] No such file or directory"
        with patch.object(m.os,"cpu_count",return_value=4):
            self.add("release","dependency","dependency")
            self.scheduler.rows["check"]={**self.scheduler.rows["release"],"phase":"compile_test"}
            real=self.runner.resource_request;calls=[]
            def vanished(value):
                if value["operation"]=="cpu"and value["container"]=="check":
                    calls.append("check");raise RuntimeError(gone)
                return real(value)
            with patch.object(self.runner,"resource_request",side_effect=vanished):
                self.scheduler.rebalance_cpu(own="release")
                self.assertIn("cpu_millis",self.scheduler.rows["release"])
                self.assertEqual(calls,["check"])
                calls.clear()
                with self.assertRaises(RuntimeError):self.scheduler.rebalance_cpu(own="check")
                self.assertEqual(calls,["check","check"])
            # One transient failure on the caller's own container: the retry succeeds.
            flaky=[gone]
            def once(value):
                if value["operation"]=="cpu"and value["container"]=="release"and flaky:raise RuntimeError(flaky.pop())
                return real(value)
            with patch.object(self.runner,"resource_request",side_effect=once):
                self.scheduler.rows.pop("check")
                self.scheduler.rebalance_cpu(own="release")
                self.assertEqual(flaky,[])

    def test_a_queued_job_keeps_its_lease_while_it_waits_for_admission(self):
        """Check f0a90617 was cancelled as 'authorization expired' while it only waited in line."""
        with patch.object(m.os,"cpu_count",return_value=2):
            self.add("existing","test")
            job={"job_id":"queued","lease_until":time.time()+.1}
            timer=threading.Timer(.5,lambda:self.scheduler.finish("existing",True));timer.start()
            try:self.scheduler.enter("queued",job,"ui_test","browser","ui_test",timeout=5)
            finally:timer.join()
            self.assertIn("queued",self.scheduler.rows);self.assertGreater(job["lease_until"],time.time())

    def test_a_revoked_job_still_stops_waiting_at_once(self):
        with patch.object(m.os,"cpu_count",return_value=2):
            self.add("existing","test")
            job={"job_id":"queued","lease_until":time.time()+60}
            timer=threading.Timer(.2,lambda:job.update(revoked=True));timer.start()
            started=time.monotonic()
            try:
                with self.assertRaisesRegex(PermissionError,"cancelled or authorization expired"):
                    self.scheduler.enter("queued",job,"ui_test","browser","ui_test",timeout=5)
            finally:timer.join()
            self.assertLess(time.monotonic()-started,3);self.assertNotIn("queued",self.scheduler.rows)

if __name__=="__main__":unittest.main()
