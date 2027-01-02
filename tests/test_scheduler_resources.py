"""Deterministic pressure transitions plus protected-control negative contracts."""
import hashlib,importlib.util,json,tempfile,unittest,time,math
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
class HistoryTests(unittest.TestCase):
    """The Builds page's graphs: the last half hour in memory, one line a minute on disk (README "Resource history")."""
    START=1_800_000_000-1_800_000_000%86400+36000
    def setUp(self):
        self.root=tempfile.TemporaryDirectory();self.now=float(self.START);self.busy=0
        self.history=m.History(self.root.name,lambda:self.now)
    def tearDown(self):self.root.cleanup()
    def sample(self,available=5*G,memory=0.,disk=59,busy=50):
        """Counters that say `busy` percent of every CPU was used since the last sample."""
        self.ticks=getattr(self,"ticks",[0]*8);self.ticks=[self.ticks[0]+busy,0,0,self.ticks[3]+100-busy,0,0,0,0]
        return {"available":available,"pressure":{"memory":memory},"disk_percent":disk,"cpu":{"count":4,"ticks":self.ticks}}
    def run_for(self,seconds,**sample):
        for _ in range(int(seconds//15)):self.now+=15;self.history.record(self.sample(**sample))
    def test_half_hour_is_bounded_oldest_first_with_nulls_for_missed_readings(self):
        self.assertIsNone(self.history.recent())
        self.history.record(self.sample());self.assertIsNone(self.history.recent())  # the first call only starts the counters
        self.run_for(30,busy=25);self.now+=1;self.history.record(self.sample());self.assertEqual(len(self.history.recent()["cpu"]),2)
        self.assertEqual((self.history.cpu_percent,self.history.recent()["cpu"]),(25.0,[25.0,25.0]))
        self.now+=44;self.history.record(self.sample(busy=100,available=2*G))  # with the 50 % of the sample in between
        value=self.history.recent()
        self.assertEqual(value["cpu"],[25.0,25.0,None,None,75.0]);self.assertEqual(value["available"][-1],2*G)
        self.assertEqual((value["step_seconds"],value["until"]),(15,int(self.now)))
        self.run_for(3600);self.assertEqual({len(self.history.recent()[k])for k in m.History.KEYS},{120})
    def test_missing_measures_are_null_and_never_raise(self):
        for _ in range(3):self.now+=15;self.history.record({"available":G})
        self.assertEqual(self.history.recent()["cpu"],[None,None]);self.assertIsNone(self.history.cpu_percent)
        self.history.record(None);self.history.record({})
    def test_clock_set_back_starts_the_half_hour_again(self):
        self.run_for(120);self.now-=600;self.run_for(45);self.assertEqual(len(self.history.recent()["cpu"]),2)
    def test_saved_minutes_join_into_steps_with_average_lowest_and_highest(self):
        self.run_for(75,busy=20);self.run_for(60,busy=60,available=3*G);self.run_for(60,busy=90)
        value=self.history.read(self.START,self.START+240)
        self.assertEqual((value["from"],value["step_seconds"],value["earliest"]),(self.START,60,self.START))
        self.assertEqual(value["cpu"]["avg"][0],20.0);self.assertEqual(value["available"]["low"][1],3*G)
        self.assertEqual((value["cpu"]["low"][1],value["cpu"]["high"][1]),(20.0,60.0))
        self.assertEqual(value["cpu"]["avg"][3],90.0)  # the minute under way, not saved yet
    def test_long_ranges_stay_bounded_and_unsaved_time_is_null(self):
        self.run_for(180);value=self.history.read(self.START-30*86400,self.START+180)
        self.assertLessEqual(len(value["cpu"]["avg"]),290);self.assertEqual(value["step_seconds"]%60,0)
        self.assertIsNone(value["cpu"]["avg"][0]);self.assertIsNotNone(value["cpu"]["avg"][-1])
        for bad in ((None,5),(5,5),(-1,5),(1.5,9),(True,9),(int(self.now)+60,int(self.now)+120)):
            with self.assertRaises(ValueError):self.history.read(*bad)
    def test_days_past_the_limit_are_removed_and_a_cut_line_is_skipped(self):
        folder=Path(self.root.name)/"history";folder.mkdir()
        day=lambda ago:folder/time.strftime("%Y-%m-%d.jsonl",time.gmtime(self.START-ago*86400))
        for ago in (31,30,1):day(ago).write_text("[1]\n")
        self.run_for(75);self.assertFalse(day(31).exists());self.assertTrue(day(30).exists());self.assertTrue(day(1).exists())
        with day(0).open("a")as stream:stream.write("[180")
        self.run_for(60);self.assertEqual([len(json.loads(line))for line in day(0).read_text().splitlines()if line!="[180"],[13,13])
        self.assertEqual(self.history.read(self.START,self.START+120)["earliest"],self.START)
    def test_a_restart_starts_from_the_saved_minutes(self):
        self.run_for(600,busy=40);self.now+=120;self.history=m.History(self.root.name,lambda:self.now)
        value=self.history.recent();self.assertEqual(value["cpu"][0],40.0);self.assertIsNone(value["cpu"][-1])
        self.assertLessEqual(len(value["cpu"]),120);self.assertEqual(value["until"],int(self.now))
        self.run_for(30,busy=70);self.assertEqual(self.history.recent()["cpu"][-1],70.0)
    def test_the_controller_samples_into_it_and_reports_cpu_use(self):
        ticks=[0]*8
        def sampler():ticks[0]+=30;ticks[3]+=70;return self.sample()|{"total":7*G,"pressure":{"cpu":0,"memory":0,"io":0},"cpu":{"count":4,"ticks":list(ticks)}}
        scheduler=m.Resources(self.root.name,Fake(),{},lambda:self.now,sampler);scheduler.history.clock=lambda:self.now
        scheduler.tick();self.now+=15;scheduler.tick()  # it samples in observe mode too
        self.assertEqual(scheduler.snapshot()["host"]["cpu_percent"],30.0);self.assertEqual(scheduler.history.recent()["cpu"],[30.0]);scheduler.close()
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
    def test_a_sampling_round_that_outlives_close_saves_nothing(self):
        """#694: it could write into the folder while that was being deleted, or over the next broker's file."""
        import threading
        self.phase();self.scheduler.stop.set();self.scheduler.path.unlink()
        late=self.scheduler.thread=threading.Thread(target=self.scheduler.persist);late.start();late.join()
        self.assertFalse(self.scheduler.path.exists())
        self.scheduler.persist();self.assertTrue(self.scheduler.path.exists())  # a job that ends after it is still saved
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

    def test_plugins_built_early_leave_the_processor_to_their_own_releases_compile(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.scheduler.policy.update(cpu_budget_millis=10000,cpu_priority="broker",cpu_floor_millis={"default":100})
            self.scheduler.cpu_budget=10
            self.phase("release","compile_release");rows=self.scheduler.rows
            rows["early"]={**rows["release"],"phase":"plugin_compile","early":True}
            self.scheduler.rebalance_cpu()
            self.assertEqual((rows["release"]["cpu_millis"],rows["early"]["cpu_millis"]),(100+7840,100+1960))
            self.scheduler.release_priority=lambda:{**m.PRIORITY_OFF,"weight":8,"other_release_weight":4};rows["release"]["release"]=rows["early"]["release"]=True
            self.scheduler.rebalance_cpu();self.assertLess(rows["early"]["cpu_millis"]*8,rows["release"]["cpu_millis"])
            # Beside another release's compile, and once its own has ended, it has an ordinary share.
            rows["release"]["job_id"]="another";self.scheduler.rebalance_cpu()
            self.assertEqual(rows["release"]["cpu_millis"],rows["early"]["cpu_millis"])

    def release_and_checks(self,priority):
        """One running release compile beside three check test phases that have run for an hour."""
        self.scheduler.policy.update(cpu_budget_millis=10000,cpu_priority="broker",cpu_phase_weights={"test":2},
                                     cpu_floor_millis={"test":1000,"default":100})
        self.scheduler.cpu_budget=10
        self.scheduler.release_priority=lambda:priority
        self.scheduler.enter("release",{"job_id":"r","operation":"build_deploy","lease_until":time.time()+60},
                             "compile_release","engine-release","plugin")
        self.scheduler.attached("release","container")
        self.assertTrue(self.scheduler.rows["release"]["release"])
        for name in ("c1","c2","c3"):
            self.scheduler.rows[name]={**self.scheduler.rows["release"],"phase":"test","release":False,"job_id":name}
        self.time+=3600
        self.scheduler.rebalance_cpu()
        return {name:row["cpu_millis"]for name,row in self.scheduler.rows.items()}

    def test_a_running_release_comes_first_and_checks_keep_their_floors(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            before=self.release_and_checks(dict(m.PRIORITY_OFF))
        # Before: an hour-old check test weighs (1+2)*2 = 6 against the compile's 1+2 = 3.
        self.assertEqual(before["release"],100+int(6900*3/21))
        self.tearDown();self.setUp()
        with patch.object(m.os,"cpu_count",return_value=11):
            after=self.release_and_checks({"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20})
        # After: the compile weighs (1+2)*8 = 24, checks keep weight 2 and no age bonus; spare 6900 split 24:6.
        self.assertEqual(after["release"],100+int(6900*24/30))
        for name in ("c1","c2","c3"):
            self.assertEqual(after[name],1000+int(6900*2/30))
            self.assertGreaterEqual(after[name],1000)   # a timing-sensitive check test keeps its floor
        self.assertGreater(after["release"],2*before["release"])

    def test_release_priority_details(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.release_and_checks({"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20})
            rows=self.scheduler.rows
            # The release's own suite on this server still outranks its own compile.
            rows["suite"]={**rows["release"],"phase":"test"}
            # A non-release phase below the check floor is raised to it.
            rows["c3"]["phase"]="dependency"
            self.scheduler.rebalance_cpu()
            self.assertGreater(rows["suite"]["cpu_millis"],rows["release"]["cpu_millis"])
            self.assertGreaterEqual(rows["c3"]["cpu_millis"],300)
            # No release running: the split and the age bonus are as before.
            for name in ("release","suite"):rows[name]["state"]="finished"
            self.scheduler.rebalance_cpu()
            self.assertEqual(rows["c1"]["cpu_millis"],rows["c2"]["cpu_millis"])
            self.assertEqual(rows["c3"]["cpu_millis"],100+int((10000-2100)*3/15))
            # An unreadable setting never stops a rebalance: it reads as off.
            self.scheduler.release_priority=lambda:(_ for _ in ()).throw(ValueError("Configuration raced an edit"))
            self.assertEqual(self.scheduler.release_first(),m.PRIORITY_OFF)

    def test_other_releases_rank_between_the_rust_release_and_checks(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.release_and_checks({"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20})
            rows=self.scheduler.rows
            del rows["c2"],rows["c3"]
            # A page release's UI test phase, not held to the check floor rule and keeping its age bonus.
            rows["page"]={**rows["release"],"phase":"ui_test","release":False,"other_release":True,"job_id":"p"}
            self.scheduler.rebalance_cpu()
            self.assertGreater(rows["page"]["cpu_millis"],rows["c1"]["cpu_millis"])
            self.assertLess(rows["page"]["cpu_millis"],rows["release"]["cpu_millis"])
            # A page release beside checks alone (no Rust release) still comes first.
            rows["release"]["state"]="finished"
            self.scheduler.rebalance_cpu()
            self.assertGreater(rows["page"]["cpu_millis"],rows["c1"]["cpu_millis"])

    def memory_scene(self,available,check_estimates):
        """A host with `available` GiB free and running check phases of the given estimates (GiB)."""
        self.sample.update(available=available*G,total=8*G);self.scheduler.tick()   # reserve: 15 % of 8 GiB
        self.scheduler.policy.update(reserve_bytes=1*G,reserve_percent=0,max_phases=8)
        self.scheduler.release_priority=lambda:{"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20}
        for n,size in enumerate(check_estimates):
            self.scheduler.rows["check%d"%n]={"job_id":"check-%d"%n,"phase":"compile_test","state":"running","estimate":size*G,
                "metrics":{},"started":100+n,"check":True,"release":False,"component":"engine-check","priority":0}
        return {"job_id":"release","operation":"build_deploy","lease_until":time.time()+60}

    def test_a_release_waiting_for_memory_stops_only_the_checks_it_needs(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[6,6,6])
            # Room for 12 GiB beside the checks: 20 - 1.2 reserve - 18 remaining < 12; stopping the youngest
            # two (12 GiB) is enough, so the oldest keeps running.
            self.assertEqual(["check-2","check-1"],self.scheduler.preempt_victims(release,12*G))
            # Fits already: nothing is stopped.
            self.assertEqual([],self.scheduler.preempt_victims(release,0))
            # Stopping every check would still not make room: nothing is stopped.
            self.assertEqual([],self.scheduler.preempt_victims(release,40*G))
            # Only a release pre-empts, and never another release.
            self.assertEqual([],self.scheduler.preempt_victims({**release,"operation":"check"},12*G))
            self.scheduler.rows["check2"].update(check=False,release=True)
            self.assertEqual(["check-1","check-0"],self.scheduler.preempt_victims(release,12*G))
            # Off: the release waits as before.
            self.scheduler.release_priority=lambda:dict(m.PRIORITY_OFF)
            self.assertEqual([],self.scheduler.preempt_victims(release,12*G))

    def peaks(self,**profiles):
        """Measured peaks (GiB) for the profiles of running check rows ("chk") and of the waiting phase ("new")."""
        self.scheduler.profiles.update({name:[int(v*G)for v in values]for name,values in profiles.items()})
        for row in self.scheduler.rows.values():row["profile"]="chk"

    def test_a_check_is_not_stopped_for_booked_memory_nobody_uses(self):
        """#422, #484 (12-24 12:50:16, check 398f54d0): 25.3 GB free, packaging booked at its 10 GB cap (2 to 5.5
        measured) and the check's compile at 12.9 GB because of one 11.7 GB peak; the compile was lost twice."""
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(21,[12])
            self.peaks(chk=[7.3,11.7,8.0,8.3,7.9,7.2,7.7,7.9,7.7,9.0,8.1,8.5])
            profile="buildkit:v0.25.1:role-context-v2:api:disk-cache-v1"
            self.scheduler.profiles[profile]=[int(v*G)for v in(3.8,3.1,2.5,3.5,2.7,2.0,2.9,3.9,4.6,4.2,2.3,5.5)]
            asked=[];self.scheduler.preempt_checks=lambda job_ids,job,trigger=None,recheck=None:asked.append(job_ids)
            cap=10*G;self.scheduler.policy["package_ram_bytes"]=cap
            self.scheduler.enter("rel",release,"package",profile,"package",timeout=5,hard_cap=cap)
            self.assertEqual([],asked);row=self.scheduler.rows["rel"]
            self.assertEqual((cap,math.ceil(int(5.5*G)*1.2)),(row["hard_cap"],row["estimate"]))
            # A compile that fits by measured needs only (9 + 9 of 19.8 GiB free over the reserve) starts beside it too.
            del self.scheduler.rows["rel"]
            self.scheduler.profiles["engine-rel"]=[int(v*G)for v in(8,9,8,11,7,8)]
            self.scheduler.enter("rel",release,"compile_release","engine-rel","engine",timeout=5,hard_cap=12*G)
            self.assertEqual([],asked);self.assertEqual("running",self.scheduler.rows["check0"]["state"])

    def test_a_check_is_stopped_when_the_measured_needs_do_not_fit(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(18,[12]);self.peaks(chk=[9]*6,new=[9]*6)
            self.assertFalse(self.scheduler.release_room(release,9*G))
            self.assertEqual(["check-0"],self.scheduler.preempt_victims(release,12*G,profile="new"))
            # What the check already holds is no longer free, so it is not counted twice.
            self.scheduler.rows["check0"]["metrics"]={"memory":2*G}
            self.assertTrue(self.scheduler.release_room(release,9*G))

    def test_measured_needs_let_only_a_release_in_beside_a_check(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(21,[12]);self.peaks(chk=[9]*6)
            room=lambda **job:self.scheduler.release_room({**release,**job},9*G)
            self.assertTrue(room());self.assertFalse(room(operation="check"))
            row=self.scheduler.rows["check0"]
            row["check"]=False;self.assertFalse(room());row["check"]=True          # no check to stop if memory runs low
            self.scheduler.policy["max_phases"]=1;self.assertFalse(room());self.scheduler.policy["max_phases"]=8
            self.scheduler.rows["old"]={**row,"job_id":"old","state":"recovery_required"};self.assertFalse(room());del self.scheduler.rows["old"]
            self.scheduler.release_priority=lambda:dict(m.PRIORITY_OFF);self.assertFalse(room())

    def test_the_measured_need_drops_one_outlier_and_falls_back_to_the_booking(self):
        need=self.scheduler.measured_need
        self.scheduler.profiles.update(few=[G]*4,one=[2*G]*6+[9*G],two=[2*G]*6+[8*G,9*G],old=[9*G,9*G]+[2*G]*12)
        self.scheduler.profiles["buildkit:x:ram-v1"]=[G]*9
        for profile,booked,expected in(("few",5*G,5*G),("one",10*G,2*G),("two",10*G,8*G),("two",3*G,3*G),("old",10*G,2*G),
                                       ("unknown",5*G,5*G),(None,5*G,5*G),("buildkit:x:ram-v1",5*G,5*G)):
            with self.subTest(profile):self.assertEqual(expected,need(profile,booked))

    def test_a_release_does_not_stop_the_same_check_twice(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[6,6,6])
            self.scheduler.stopped_checks=lambda job_id:{"check-2"}if job_id=="release"else set()
            self.assertEqual(["check-1","check-0"],self.scheduler.preempt_victims(release,12*G))
            self.assertEqual(["check-2","check-1"],self.scheduler.preempt_victims({**release,"job_id":"other"},12*G))
            # It is spared for a while only: the release never waits it out.
            self.assertEqual(["check-1","check-0"],self.scheduler.preempt_victims(release,12*G,waited=m.SPARE_SECONDS-1))
            self.assertEqual(["check-2","check-1"],self.scheduler.preempt_victims(release,12*G,waited=m.SPARE_SECONDS))
            self.assertEqual(["check-2","check-1"],self.scheduler.preempt_victims(release,12*G,waited=15,timeout=60))
            self.scheduler.stopped_checks=lambda job_id:1/0   # unreadable: as without a reader
            self.assertEqual(["check-2","check-1"],self.scheduler.preempt_victims(release,12*G))

    def test_a_release_still_gets_in_past_a_check_it_stopped_before(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11),patch.object(m,"SPARE_SECONDS",.2):
            release=self.memory_scene(18,[12]);self.peaks(chk=[9]*6);self.scheduler.profiles["engine-rel"]=[9*G]*6
            self.scheduler.stopped_checks=lambda job_id:{"check-0"};asked=[]
            def stop(job_ids,job,trigger=None,recheck=None):
                asked.append(time.monotonic()-began)
                for row in self.scheduler.rows.values():
                    if row["job_id"]in job_ids:row["state"]="finished"
            self.scheduler.preempt_checks=stop;began=time.monotonic()
            self.scheduler.enter("rel",release,"compile_release","engine-rel","engine",timeout=5,hard_cap=12*G)
            self.assertEqual(1,len(asked));self.assertGreaterEqual(asked[0],.2)

    def test_no_check_is_stopped_when_the_booked_estimates_would_not_fit_without_it(self):
        """Without the last stoppable check the booked estimates count again: stopping it must let the release in."""
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            for own,victims in ((4,[]),(1,["check-0"])):
                self.scheduler.rows.clear();release=self.memory_scene(15.3,[12]);self.peaks(chk=[9]*6);self.scheduler.profiles["engine-rel"]=[9*G]*6
                self.scheduler.profiles["own-test"]=[1*G]*6
                self.scheduler.rows["own"]={**self.scheduler.rows["check0"],"job_id":"rel","check":False,"phase":"test","profile":"own-test","estimate":own*G}
                with self.subTest(own):self.assertEqual(victims,self.scheduler.preempt_victims(release,12*G,profile="engine-rel"))

    def test_booked_estimates_count_where_the_controller_could_not_stop_the_check(self):
        """Beside a check's test phase, or with every place taken, nothing changes: the release still stops the check."""
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(21,[12]);self.peaks(chk=[4]*6);self.scheduler.profiles["engine-rel"]=[4*G]*6
            victims=lambda:self.scheduler.preempt_victims(release,12*G,profile="engine-rel")
            self.assertEqual((True,[]),(self.scheduler.release_room(release,4*G),victims()))
            self.scheduler.rows["check0"]["phase"]="test"
            self.assertEqual((False,["check-0"]),(self.scheduler.release_room(release,4*G),victims()))
            self.scheduler.rows["check0"]["phase"]="compile_test";self.scheduler.policy["max_phases"]=1
            self.assertEqual((False,["check-0"]),(self.scheduler.release_room(release,4*G),victims()))

    def test_the_slice_is_asked_for_measured_needs_when_they_let_a_release_in(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(21,[12]);self.peaks(chk=[9]*6);self.scheduler.profiles["engine-rel"]=[8*G]*6
            self.scheduler.enter("rel",release,"compile_release","engine-rel","engine",timeout=5,hard_cap=12*G)
            asked=[c for c in self.runner.calls if c["operation"]=="initialize"and"required_bytes"in c]
            self.assertEqual(17*G,asked[-1]["required_bytes"])

    def test_release_admission_stops_checks_then_starts(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[10])
            asked=[]
            def stop(job_ids,job,trigger=None,recheck=None):
                asked.append((list(job_ids),job["job_id"]))
                for row in self.scheduler.rows.values():
                    if row["job_id"]in job_ids:row["state"]="finished"   # the check's phase ended
            triggers=[]
            def recorded(job_ids,job,trigger=None,recheck=None):
                triggers.append(trigger);stop(job_ids,job)
            self.scheduler.preempt_checks=recorded
            self.scheduler.enter("rel",release,"compile_release","engine-release-x","engine",timeout=5,hard_cap=12*G)
            self.assertEqual([(["check-0"],"release")],asked)
            (trigger,)=triggers
            self.assertEqual(("admission_headroom","compile_release"),(trigger["rule"],trigger["phase"]))
            for key in ("estimate_bytes","available_bytes","reserve_bytes","sampled_at"):self.assertIn(key,trigger)
            self.assertEqual("admitted",self.scheduler.rows["rel"]["state"])
            self.assertEqual("preempting_checks",release["last_resource_wait"]["reason"])
            self.assertEqual(12*G,trigger["need_bytes"])
            self.assertEqual([{"job_id":"check-0","phase":"compile_test","need_bytes":10*G,"used_bytes":0}],trigger["running"])

    def test_the_check_that_loses_least_is_stopped(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[6,12,12]);s=self.scheduler;s.clock=lambda:1000.
            row=lambda n,**v:s.rows["check%d"%n].update(v);victims=lambda:s.preempt_victims(release,6*G)
            for n,ago in enumerate((10,1980,600)):row(n,started=1000.-ago)
            # check-0 is the youngest and frees too little; it is not stopped along with one that is enough alone.
            s.host={**s.host,"available":int(s.reserve()+26*G)};self.assertEqual(["check-2"],victims())
            # Work of phases that ended counts, a wait does not.
            row(2,work_before=2000);self.assertEqual(["check-1"],victims())
            # One that was stopped before goes last.
            row(1,stops=1);self.assertEqual(["check-2"],victims())
            self.assertEqual(["check-0"],s.preempt_victims(release,6*G,slice_refused=True))
    def test_a_phase_records_the_work_since_the_check_last_started_over(self):
        self.memory_scene(40,[]);s=self.scheduler
        done=lambda at,seconds,outcome="completed":{"heartbeat_at":at,"elapsed_seconds":seconds,"outcome":outcome}
        job={"job_id":"c","operation":"check","lease_until":time.time()+60,"preemptions":[{"at":100},{"at":200}],
             "execution_history":[done(150,40),done(201,30,"cancelled"),done(250,20),done(260,5)]}
        s.enter("c",job,"test","t","test",timeout=5);self.assertEqual((2,25),(s.rows["c"]["stops"],s.rows["c"]["work_before"]))
        self.assertEqual(5,s.work_before({**job,"requeued_at":255}))  # a broker restart starts it over too
        self.assertEqual(45,s.work_before({"execution_history":[done(150,40),done(155,20),done(145,5)]}))  # side by side: once
        self.assertEqual(0,s.work_before({}))
    def test_no_check_is_stopped_while_the_pressure_controller_stops_one(self):
        self.memory_scene(20,[9,9]);s=self.scheduler
        self.assertFalse(s.stop_under_way(set(),None))
        s.controller_stop=("check-0",time.monotonic());self.assertTrue(s.stop_under_way(set(),None))
        s.controller_stop=("check-0",time.monotonic()-m.STOP_SECONDS);self.assertFalse(s.stop_under_way(set(),None))
        s.controller_stop=("check-0",time.monotonic());s.rows["check0"]["state"]="finished";s.freed_at=None;self.assertFalse(s.stop_under_way(set(),None))
        s.freed_at=time.monotonic();self.assertTrue(s.stop_under_way(set(),None))  # ended, its memory not read yet
    def test_checks_wait_for_memory_in_queue_order_also_one_that_was_stopped(self):
        """A stopped check starts to wait again last; it goes before the checks ordered after it, never before older ones."""
        start=self.line_scene(4,[8]);s=self.scheduler
        for name,placed in(("newer",300),("older",100),("again",200)):
            self.in_line_or_waiting(start(name,6,created_at=placed,**({"preemptions":[{"at":time.time()}]}if name=="again"else{})))
        self.until(lambda:len(s.waiters)==3);ahead=lambda name:[w["job_id"]for w in s.waiting_ahead({"job_id":name},s.waiters[name]["place"])]
        self.assertEqual(([],["older"],["older","again"]),(ahead("older"),ahead("again"),ahead("newer")))
        self.assertEqual((5,3,1),tuple(s.check_place(job,7)for job in({"line_place":5,"queue_key":3,"created_at":1},{"queue_key":3,"created_at":1},{"created_at":1})))
    def test_a_stopped_check_on_its_way_back_keeps_later_checks_off_its_memory(self):
        """Once the release moved on, a later check took the memory before the stopped one had got as far as asking for it."""
        start=self.line_scene(12,[]);s=self.scheduler
        back=[{"job_id":"back","task_id":"task-back","phase":"compile_test","estimate":9*G,"component":"back","since":0,"place":200}]
        s.stopped_checks_line=lambda:back
        newer=start("newer",9,created_at=300);self.in_line(newer)
        self.assertEqual("back",newer["resource_waiting"]["owners"][0]["job_id"])
        start("small",2,created_at=400);self.until(lambda:"small"in s.rows)     # both fit: nothing is held up
        start("older",9,created_at=100);self.until(lambda:"older"in s.rows)     # ordered before it: not passed by it
        self.end("older");self.end("small");back.clear();self.until(lambda:"newer"in s.rows)
        s.stopped_checks_line=lambda:1/0;self.assertEqual([],s.stopped_line())
    def in_line_or_waiting(self,job):self.until(lambda:job.get("resource_waiting"))
    def stopping(self,ends_after,reads_after=.3):
        """A release waits beside two checks, one of them enough; a stopped check ends after a while and its memory is read
        later still. Returns who was stopped, in order."""
        import threading
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[9,9]);s=self.scheduler;asked=[]
            for row in s.rows.values():row["metrics"]={"memory":4*G}
            s.host={**s.host,"available":int(s.reserve()+13*G)};before=s.host["available"]
            def end(job_id):
                with s.condition:
                    for row in s.rows.values():
                        if row["job_id"]==job_id:row["state"]="finished"
                    s.freed_at=time.monotonic();s.condition.notify_all()
                def read():
                    with s.condition:s.host={**s.host,"available":s.host["available"]+4*G};s.freed_at=None;s.condition.notify_all()
                threading.Timer(reads_after,read).start()
            def stop(job_ids,job,trigger=None,recheck=None):
                asked.append(list(job_ids))
                if ends_after is not None:
                    for job_id in job_ids:threading.Timer(ends_after,end,[job_id]).start()
            s.preempt_checks=stop
            try:s.enter("rel",release,"compile_release","engine-release-x","engine",timeout=4,hard_cap=12*G)
            except TimeoutError:pass
            return asked
    def test_no_second_check_is_stopped_while_the_first_still_ends(self):
        """12-24 14:23:32: release 516e379f stopped 0906c12f, and cb365f98 0.6 s later though the first was enough."""
        self.assertEqual([["check-1"]],self.stopping(1.2))
    def test_another_check_is_stopped_when_the_first_does_not_end(self):
        from unittest.mock import patch
        with patch.object(m,"STOP_SECONDS",1):self.assertEqual([["check-1"],["check-0"]],self.stopping(None))
    def test_a_release_starts_beside_a_check_when_memory_admits_both(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(40,[10])
            asked=[]
            self.scheduler.preempt_checks=lambda job_ids,job,trigger=None,recheck=None:asked.append(job_ids)
            self.scheduler.enter("rel",release,"compile_release","engine-release-y","engine",timeout=5,hard_cap=12*G)
            self.assertEqual([],asked)
            self.assertEqual("running",self.scheduler.rows["check0"]["state"])

    def test_a_capped_compile_is_admitted_at_its_measured_peak_not_its_cap(self):
        self.scheduler.release_priority=lambda:{**m.PRIORITY_OFF,"weight":8,"compiler_margin_percent":20}
        cap=12*G
        # Fewer than 5 measured peaks: the cap, as before.
        self.scheduler.profiles["engine:rust1.90:release"]=[6*G,7*G]
        self.assertEqual(cap,self.scheduler.compiler_estimate("engine:rust1.90:release",cap))
        # 12-20 measured peaks of the release compile (GiB): the largest of the last 12 plus 20 %.
        peaks=[5.34,5.0,6.22,5.87,5.99,4.14,9.15,7.68,8.39,6.07,6.7,7.12]
        self.scheduler.profiles["engine:rust1.90:release"]=[int(p*G)for p in peaks]
        self.assertEqual(math.ceil(int(9.15*G)*1.2),self.scheduler.compiler_estimate("engine:rust1.90:release",cap))
        # Never above the cap; margin 0 is off.
        self.scheduler.profiles["engine:rust1.90:release"]=[11*G]*6
        self.assertEqual(cap,self.scheduler.compiler_estimate("engine:rust1.90:release",cap))
        self.scheduler.release_priority=lambda:dict(m.PRIORITY_OFF)
        self.assertEqual(cap,self.scheduler.compiler_estimate("engine:rust1.90:release",cap))

    def line_scene(self,available,running):
        """`available` GiB above the reserve, checks of these estimates running; returns start(name, GiB, ...) for waiting phases."""
        import threading
        self.memory_scene(available,running);s=self.scheduler
        s.reserve=lambda:0;s.release_priority=lambda:dict(m.PRIORITY_OFF);s.enabled=True;s.initialized=True
        s.estimate=lambda profile,kind:int(float(profile)*G);s.persist=lambda:None
        jobs,threads={},[]
        def stop():
            for job in jobs.values():job["revoked"]=True
            for thread in threads:thread.join(5)
        self.addCleanup(stop)
        def start(name,size,operation="check",kind="other",**job):
            jobs[name]={"job_id":name,"task_id":"task-"+name,"operation":operation,"lease_until":time.time()+60,"artifact_component":name,**job}
            def run():
                try:s.enter(name,jobs[name],"ui_test" if kind=="ui_test" else "test" if operation=="check" else "package",str(size),kind,timeout=30)
                except Exception as error:jobs[name]["error"]=error
            thread=threading.Thread(target=run,daemon=True);threads.append(thread);thread.start()
            self.until(lambda:name in s.waiters or name in s.rows or"error"in jobs[name]);return jobs[name]
        return start
    def until(self,test):
        end=time.monotonic()+5
        while not test():
            self.assertLess(time.monotonic(),end);time.sleep(.01)
    def end(self,row):
        """A running phase ends and free memory was read since; what it had booked is free again (its use was 0)."""
        with self.scheduler.condition:self.scheduler.rows[row]["state"]="finished";self.scheduler.condition.notify_all()
    def in_line(self,job):self.until(lambda:(job.get("resource_waiting")or{}).get("reason")=="waiting_in_line")

    def test_nobody_passes_between_the_end_of_a_phase_and_the_next_memory_reading(self):
        """Its memory was in no reading for up to half a second: the large waiter seemed to fit never, a small one passed."""
        start=self.line_scene(3,[]);s=self.scheduler;rows=s.rows                 # 12 GiB in all, 9 used by the running one
        rows["runs"]={"job_id":"runs","phase":"test","profile":"9","state":"running","estimate":9*G,"metrics":{"memory":9*G,"peak_memory":9*G},"started":1,"check":True,"component":"x"}
        start("large",11);small=start("small",2);self.in_line(small)
        s.finish("runs",True);time.sleep(.7)
        self.assertEqual(set(),{"large","small"}&set(rows))
        with s.condition:s.host={**s.host,"available":12*G};s.freed_at=None;s.condition.notify_all()
        self.until(lambda:"large"in rows);self.assertNotIn("small",rows)

    def test_a_memory_reading_counts_only_if_it_began_after_the_phase_ended(self):
        s=self.scheduler;real=s.sampler
        s.freed_at=time.monotonic();s.tick();self.assertIsNone(s.freed_at)
        def late():
            value=real();s.freed_at=time.monotonic();return value
        s.sampler=late;s.tick();self.assertIsNotNone(s.freed_at)

    def test_a_release_keeps_its_priority_while_another_phase_of_it_runs(self):
        start=self.line_scene(12,[]);rows=self.scheduler.rows
        rows["own"]={"job_id":"release","phase":"compile_release","state":"running","estimate":8*G,"metrics":{},"started":1,"check":False,"component":"engine"}
        start("release",9,operation="build_deploy",artifact_component="engine")
        self.assertTrue(self.scheduler.waiters["release"]["for_memory"])
        check=start("check",4);self.in_line(check);self.assertEqual("release",check["resource_waiting"]["owners"][0]["first_because"])

    def test_a_phase_of_the_same_component_does_not_pass(self):
        start=self.line_scene(12,[8]);start("first",8,artifact_component="ui-browser")
        second=start("second",3,artifact_component="ui-browser");self.in_line(second)

    def test_memory_does_not_stay_idle_behind_a_waiter_that_is_itself_held(self):
        start=self.line_scene(12,[8]);start("a",11);b=start("b",3.5);self.in_line(b)
        start("c",1);self.until(lambda:"c"in self.scheduler.rows);self.assertNotIn("b",self.scheduler.rows)

    def test_a_check_whose_wait_timed_out_keeps_its_place(self):
        start=self.line_scene(12,[10]);s=self.scheduler
        first={"job_id":"first","operation":"check","lease_until":time.time()+60,"artifact_component":"first"}
        with self.assertRaises(m.AdmissionTimeout):s.enter("first",first,"test","9","other",timeout=.2)
        self.assertEqual({},{k:v for k,v in s.waiters.items()});since=first["line_since"]["9"]
        second=start("second",9)
        again=start("first",9,line_since=first["line_since"]);self.assertEqual(since,s.waiters["first"]["since"])
        self.until(lambda:[w["job_id"]for w in(second["resource_waiting"].get("ahead")or[])]==["first"])
        self.end("check0");self.until(lambda:"first"in s.rows);self.assertNotIn("second",s.rows);self.assertNotIn("line_since",again)

    def page_scene(self,free=20):
        """The page test slot is taken by "page0"; returns start(name, operation, waited seconds) and next(), which frees
        it and says who got it."""
        start=self.line_scene(free,[1]);s=self.scheduler;held=["check0"];s.rows["check0"].update(component=m.PAGE_TESTS)
        def page(name,operation="check",waited=0):
            job=start(name,1,operation,"ui_test",line_since={"1":time.time()-waited}if waited else{})
            self.until(lambda:s.waiters.get(name,{}).get("for_slot"));return job
        def following():
            self.end(held[0]);taken=lambda:[n for n,r in s.rows.items()if r["component"]==m.PAGE_TESTS and r["state"]!="finished"]
            self.until(taken);time.sleep(.05);self.assertEqual(1,len(taken()));held[0]=taken()[0]
            s.rows[held[0]]["state"]="running";return held[0]
        return page,following
    def test_a_release_gets_the_page_test_slot_before_checks_and_the_longest_waiting_first(self):
        page,following=self.page_scene();old=page("old-check",waited=100);page("new-check");page("page","ui_deploy");page("build","build_deploy")
        self.assertEqual("check0",next(n for n,r in self.scheduler.rows.items()if r["state"]=="running"))  # the running one goes on
        self.assertEqual(["page","build","old-check","new-check"],[following()for _ in range(4)])
    def test_a_check_that_waited_long_gets_the_next_page_test_and_then_a_release_again(self):
        page,following=self.page_scene()
        for name,waited in(("check-a",1000),("check-b",950),("check-c",10)):page(name,waited=waited)
        first=page("first","ui_deploy");page("second","build_deploy")
        self.end("check0");self.until(lambda:"check-a"in self.scheduler.rows)
        self.until(lambda:(first.get("resource_waiting")or{}).get("reason")in("component_busy","waiting_in_line"))
        self.scheduler.rows["check0"]["state"]="finished";order=[]
        for held in("check-a","first","check-b","second","check-c"):
            self.until(lambda:held in self.scheduler.rows);order.append(held);self.scheduler.rows[held]["state"]="running";time.sleep(.05)
            self.assertEqual([held],[n for n,r in self.scheduler.rows.items()if r["state"]!="finished"]);self.end(held)
    def beside_scene(self,free,most=2,room=10):
        """One page test (1 GiB) runs with free GiB above the reserve; returns start(name, GiB, ...)."""
        start=self.line_scene(free,[1]);s=self.scheduler;s.rows["check0"].update(component=m.PAGE_TESTS);s.page_tests=lambda:(most,room*G)
        return lambda name,size=2,operation="check":start(name,size,operation,"ui_test")
    def alone(self,name):
        self.until(lambda:self.scheduler.waiters.get(name,{}).get("for_slot"));time.sleep(.6);self.assertNotIn(name,self.scheduler.rows)
    def test_a_second_page_test_runs_only_with_room_left_for_a_compile(self):
        page=self.beside_scene(13);job=page("second");self.until(lambda:"second"in self.scheduler.rows)
        self.assertTrue(job["page_test_beside"]);self.assertTrue(self.scheduler.rows["second"]["beside"])
        self.scheduler.rows["second"]["state"]="running";page("third",.1);self.alone("third")
    def test_a_second_page_test_waits_when_a_compile_would_no_longer_fit(self):
        page=self.beside_scene(12.9);page("second");self.alone("second")
        self.end("check0");self.until(lambda:"second"in self.scheduler.rows);self.assertFalse(self.scheduler.rows["second"]["beside"])
    def test_a_second_page_test_waits_for_a_release_about_to_compile_and_for_who_waits_for_memory(self):
        page=self.beside_scene(40);s=self.scheduler;s.release_priority=lambda:{**m.PRIORITY_OFF,"weight":8};s.release_compile_pending=lambda:True
        page("second");self.alone("second")
        with s.condition:s.waiters["big"]={**s.waiters["second"],"job_id":"big","component":"big","for_slot":False,"for_memory":True,"seen":time.monotonic()+30}
        s.release_compile_pending=lambda:False;time.sleep(.6);self.assertNotIn("second",s.rows)
        with s.condition:s.waiters.pop("big")
        self.until(lambda:"second"in s.rows)
    def test_beside_a_release_the_second_page_test_gets_a_checks_share(self):
        given={};s=self.scheduler;s.release_priority=lambda:{**m.PRIORITY_OFF,"weight":8,"other_release_weight":4,"check_floor_millis":300}
        s.cpu_budget=10;s.cpu_capacity=lambda:10000;s.allocate_cpu=lambda name,millis:given.update({name:millis})
        row={"job_id":"j","phase":"ui_test","state":"running","priority":0,"started":s.clock(),"estimate":G,"metrics":{},"release":True}
        s.rows={"first":dict(row),"second":{**row,"beside":True}};s.rebalance_cpu()
        self.assertGreater(given["first"],4*given["second"]);self.assertGreaterEqual(given["second"],1000)
    def test_the_page_test_settings_are_bounded_and_read_live(self):
        config=module("config");self.assertEqual((2,10*G),config.page_tests(config.scheduler_defaults()));self.assertEqual(1,config.page_tests({})[0])
        self.assertLessEqual({"page_tests_max","page_tests_free_bytes"},config.LIVE_KEYS)
        self.assertLessEqual({"page_test_lanes","page_tests_follow_live"},config.ADOPT_KEYS);config.page_tests({"page_test_lanes":4,"page_tests_follow_live":False})
        for bad in({"page_test_lanes":0},{"page_test_lanes":5},{"page_test_lanes":True},{"page_tests_follow_live":1}):
            with self.assertRaisesRegex(ValueError,"page_test"):config.page_tests(bad)
        for bad in({"page_tests_max":0},{"page_tests_max":True},{"page_tests_free_bytes":G}):
            with self.assertRaisesRegex(ValueError,"page_tests_max"):config.page_tests(bad)
    def test_one_page_test_at_a_time_when_switched_off_or_unreadable(self):
        page=self.beside_scene(40,most=1);page("second");self.alone("second")
        self.scheduler.page_tests=lambda:1/0;self.alone("second")
    def test_a_page_test_that_waits_for_something_else_holds_nobody_up(self):
        page,following=self.page_scene();s=self.scheduler;page("release","build_deploy");check=page("check")
        with s.condition:s.waiters["release"]["for_slot"]=False
        self.assertEqual([],s.page_tests_ahead(check,{"check":True,"release":False,"since":time.time(),"place":time.time()}))
        with s.condition:s.waiters["release"].update(for_slot=True,seen=time.monotonic()-m.WAITER_LOST_SECONDS-1)
        self.assertEqual([],s.page_tests_ahead(check,{"check":True,"release":False,"since":time.time(),"place":time.time()}))
    def test_a_held_page_test_says_who_goes_first(self):
        page,following=self.page_scene();s=self.scheduler;check=page("check")
        with s.condition:
            s.waiters["ghost"]={**s.waiters["check"],"job_id":"ghost","task_id":"task-ghost","check":False,"release":True,"seen":time.monotonic()+30}
        self.end("check0");self.in_line(check);wait=check["resource_waiting"]
        self.assertEqual((m.PAGE_TESTS,"ghost","release"),(wait["resource"],wait["owners"][0]["job_id"],wait["owners"][0]["first_because"]))
        with s.condition:s.waiters.pop("ghost")
        self.until(lambda:"check"in s.rows)
    def test_the_check_that_waited_longest_goes_first(self):
        """12-24: check c133a4e4 waited 1,329 s for memory while three checks that began waiting later got in."""
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=33):
            start=self.line_scene(12,[10]);rows=self.scheduler.rows
            first=start("first",9);second=start("second",9);third=start("third",9)
            self.until(lambda:len((third.get("resource_waiting")or{}).get("ahead",[]))==2)
            self.assertEqual("headroom",first["resource_waiting"]["reason"])
            self.assertEqual([("check-0",10*G)],[(o["job_id"],o["estimate_bytes"])for o in first["resource_waiting"]["owners"]])  # #483
            for ends,goes,waits in (("check0","first",{"second","third"}),("first","second",{"third"}),("second","third",set())):
                self.end(ends);self.until(lambda:goes in rows);self.assertEqual(set(),waits&set(rows))
            self.assertEqual(["first","second"],[w["job_id"]for w in third["last_resource_wait"]["ahead"]])
            self.assertEqual({"job_id":"first","task_id":"task-first","phase":"test","state":"waiting"},
                             {k:v for k,v in third["last_resource_wait"]["ahead"][0].items()if k not in("since","first_because")})

    def test_a_smaller_phase_passes_only_if_the_larger_one_starts_no_later(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=33):
            start=self.line_scene(20,[8,8]);rows=self.scheduler.rows           # 4 GiB free; 12 when either ends
            start("large",11)
            start("small",1);self.until(lambda:"small"in rows)                  # beside it 11 fit all the same
            medium=start("medium",2)                                             # 1 more would leave only 9 of the 11
            self.until(lambda:(medium.get("resource_waiting")or{}).get("reason")=="waiting_in_line")
            self.assertEqual(["large"],[w["job_id"]for w in medium["resource_waiting"]["owners"]])
            self.end("check0");self.until(lambda:"large"in rows)
            self.assertNotIn("medium",rows)
            self.end("check1");self.until(lambda:"medium"in rows)

    def test_a_waiter_that_can_never_fit_beside_what_runs_leaves_memory_to_others(self):
        start=self.line_scene(20,[8]);start("huge",30)
        start("small",5);self.until(lambda:"small"in self.scheduler.rows)

    def test_a_place_counts_like_memory(self):
        start=self.line_scene(40,[8,8]);self.scheduler.policy["max_phases"]=2
        start("first",9);second=start("second",1)
        self.until(lambda:(second.get("resource_waiting")or{}).get("ahead"))
        self.end("check0");self.until(lambda:"first"in self.scheduler.rows);self.assertNotIn("second",self.scheduler.rows)
        self.end("check1");self.until(lambda:"second"in self.scheduler.rows)

    def test_a_waiter_that_is_cancelled_or_gone_gives_up_its_place(self):
        start=self.line_scene(12,[10]);s=self.scheduler
        first=start("first",12);second=start("second",2)
        self.until(lambda:(second.get("resource_waiting")or{}).get("reason")in("waiting_in_line",)or"second"in s.rows)
        self.assertNotIn("second",s.rows)
        first["revoked"]=True
        self.until(lambda:"second"in s.rows);self.assertNotIn("first",s.waiters);self.assertIsInstance(first["error"],PermissionError)
        s.waiters["ghost"]={"job_id":"ghost","task_id":None,"phase":"test","component":"g","estimate":10*G,"since":0,"place":0,"for_memory":True,
                            "slice_refused":False,"check":True,"release":False,"seen":time.monotonic()}
        self.assertEqual(1,len(s.waiting_ahead(second,time.time())))
        s.waiters["ghost"]["seen"]-=m.WAITER_LOST_SECONDS+1
        self.assertEqual([],s.waiting_ahead(second,time.time()));del s.waiters["ghost"]

    def test_a_release_waits_for_no_check_and_goes_before_every_check(self):
        start=self.line_scene(12,[10]);rows=self.scheduler.rows
        old=start("old-check",9);release=start("release",9,operation="build_deploy")
        self.until(lambda:[w["job_id"]for w in(old.get("resource_waiting")or{}).get("ahead",[])]==["release"])
        self.assertNotIn("ahead",release["resource_waiting"])
        self.end("check0");self.until(lambda:"release"in rows);self.assertNotIn("old-check",rows)
        for job in ({"operation":"ui_deploy"},{"operation":"check","check_task":"early_release"}):
            self.assertTrue(self.scheduler.for_release(job))

    def test_who_waits_for_something_else_or_belongs_to_the_same_job_holds_nobody_up(self):
        start=self.line_scene(12,[10]);s=self.scheduler
        waiter={"job_id":"other","task_id":None,"phase":"test","component":"o","estimate":12*G,"since":0,"place":0,"for_memory":True,"slice_refused":False,
                "check":True,"release":False,"seen":time.monotonic()+600}
        ahead=lambda **change:s.waiters.__setitem__("w",{**waiter,**change})or len(s.waiting_ahead({"job_id":"me"},time.time()))
        self.assertEqual((1,0,0,0),(ahead(),ahead(for_memory=False),ahead(job_id="me"),ahead(place=time.time()+9)))
        # The build slice refused it: how much it lacks is unknown, so nothing new gets in until something ends.
        self.assertTrue(s.delays({"estimate":G,"component":"m"},{**waiter,"estimate":G,"slice_refused":True}))
        self.end("check0");self.assertFalse(s.delays({"estimate":G,"component":"m"},{**waiter,"estimate":G,"slice_refused":True}));s.waiters.clear()

    def test_admission_and_the_slice_check_use_the_measured_estimate(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.sample.update(available=40*G,total=64*G);self.scheduler.tick()
            self.scheduler.release_priority=lambda:{**m.PRIORITY_OFF,"compiler_margin_percent":20}
            self.scheduler.profiles["engine:rust1.90:release"]=[int(7*G)]*6
            self.scheduler.initialized=False
            self.scheduler.enter("rel",{"job_id":"r","operation":"build_deploy","lease_until":time.time()+60},
                                 "compile_release","engine:rust1.90:release","engine",timeout=5,hard_cap=12*G)
            row=self.scheduler.rows["rel"]
            self.assertEqual(math.ceil(7*G*1.2),row["estimate"])
            self.assertEqual(12*G,row["hard_cap"])
            asked=[c for c in self.runner.calls if c["operation"]=="initialize"and "required_bytes"in c]
            # 12-21: caps (12 GiB each) made a release and a check compile exceed the 23.56 GB slice; measured needs fit.
            self.assertEqual(math.ceil(7*G*1.2),asked[-1]["required_bytes"])

    def test_a_check_that_outgrows_its_estimate_while_a_release_compiles_is_stopped_not_the_release(self):
        # The check was admitted at its measured need (12-21: estimate 2.75 GiB, real peak 2.87 GiB) and grows
        # past it; when the host falls below its reserve the controller stops the check, never the release.
        on={**m.PRIORITY_OFF,"weight":8,"compiler_margin_percent":20,"preempt_checks":True}
        self.pressure_scene(on)
        self.scheduler.rows["chk"].update(estimate=int(2.75*G))
        real=self.runner.resource_request
        def grown(value):
            result=real(value)
            if value["operation"]=="stats":result=dict(result,memory={"rel":7*G,"chk":9*G}.get(value["container"],G))
            return result
        self.runner.resource_request=grown
        stopped=[];self.scheduler.preempt_checks=lambda job_ids,job,trigger=None,recheck=None:stopped.append(list(job_ids))
        self.scheduler.tick()
        self.assertEqual([["check"]],stopped)
        self.assertEqual("running",self.scheduler.rows["rel"]["state"])

    def test_a_release_refused_by_the_build_slice_stops_the_youngest_check_compile(self):
        # 12-21 09:44: check 0f53c1d4 (pushed off the sidekick) compiled on the server; release e3e27546's compile
        # waited 169 s because the slice refused both, although host memory was free and nothing was stopped.
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(40,[3])
            self.scheduler.rows["check0"].update(hard_cap=12*G)
            real=self.runner.resource_request
            def slice(value):
                if value["operation"]=="initialize":
                    running=any(r.get("check")and r["state"]=="running"for r in self.scheduler.rows.values())
                    return {"admitted":not running}
                return real(value)
            self.runner.resource_request=slice
            self.scheduler.initialized=False
            stopped=[]
            def stop(job_ids,job,trigger=None,recheck=None):
                stopped.append(list(job_ids));self.slice_trigger=trigger
                for row in self.scheduler.rows.values():
                    if row["job_id"]in job_ids:row["state"]="finished"
            self.scheduler.preempt_checks=stop
            self.scheduler.enter("rel",release,"compile_release","engine-release-z","engine",timeout=5,hard_cap=12*G)
            self.assertEqual([["check-0"]],stopped)
            self.assertEqual("slice_refused",self.slice_trigger["rule"])
            self.assertEqual("admitted",self.scheduler.rows["rel"]["state"])

    def test_a_stopped_check_counts_what_it_really_holds(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            release=self.memory_scene(20,[1])
            # Estimated at 1 GiB but holding 9 GiB (free memory 11 GiB, reserve 1.2): the shortfall for a 12 GiB
            # compile is 2.2 GiB; counting only the estimate (1 GiB) stopped nothing, its real use covers it.
            self.scheduler.rows["check0"]["metrics"]={"memory":9*G}
            self.scheduler.host["available"]=11*G
            self.assertEqual(["check-0"],self.scheduler.preempt_victims(release,12*G))

    def test_a_check_compile_waits_while_a_release_has_its_compile_ahead(self):
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.memory_scene(40,[])
            pending=[True]
            self.scheduler.release_compile_pending=lambda:pending[0]
            check={"job_id":"chk","operation":"check","artifact_component":"engine-check","lease_until":time.time()+60}
            with self.assertRaises(m.AdmissionTimeout):
                self.scheduler.enter("c1",check,"compile_test","engine:rust1.90:compile_test","engine",timeout=.3,hard_cap=12*G)
            self.assertEqual("release_compile_ahead",check["last_resource_wait"]["reason"])
            # Its dependency step (not a compile) is not held, and once the release compile started it goes.
            self.scheduler.enter("d1",dict(check),"dependency","engine:rust1.90:dependency","engine",timeout=.3)
            pending[0]=False
            self.scheduler.enter("c2",dict(check),"compile_test","engine:rust1.90:compile_test","engine",timeout=.3,hard_cap=12*G)
            self.assertEqual("admitted",self.scheduler.rows["c2"]["state"])
            # Release priority off: never held.
            pending[0]=True;self.scheduler.release_priority=lambda:dict(m.PRIORITY_OFF)
            self.scheduler.enter("c3",{**check,"job_id":"chk3"},"compile_test","engine:rust1.90:compile_test","engine",timeout=.3,hard_cap=12*G)

    def pressure_scene(self,priority,check=True):
        """A release compile grown past its admitted estimate (10 GiB used of 7 admitted) beside a check compile,
        with the host below its reserve."""
        self.scheduler.release_priority=lambda:priority
        base={"state":"running","container_id":"container","priority":0,"metrics":{},"estimate":7*G,"hard_cap":12*G,"revision":0}
        self.scheduler.rows["rel"]={**base,"job_id":"release","phase":"compile_release","release":True,"started":100}
        if check:
            self.scheduler.rows["chk"]={**base,"job_id":"check","phase":"compile_test","check":True,"started":101}
        self.sample.update(available=int(.3*G),total=7*G,swap_free=0,swap_total=0)
        # Live usage by container: the release compile is the largest, so largest-first would pick it.
        real=self.runner.resource_request
        def stats(value):
            result=real(value)
            if value["operation"]=="stats":result=dict(result,memory={"rel":10*G,"chk":6*G}.get(value["container"],G))
            return result
        self.runner.resource_request=stats

    def test_memory_pressure_with_plenty_of_free_memory_stops_and_freezes_nothing(self):
        # 12-21 sampling: during release image builds PSI some reached 8.7 % with 21-23 GB free (4.5 times the
        # reserve); check 9d24ed16 lost about 4 min to such a stop. With the factor 2, pressure counts only under
        # 2 x the reserve. The default stays 0 (the old rule) until the user decides.
        on={**m.PRIORITY_OFF,"weight":8,"compiler_margin_percent":20,"preempt_checks":True}
        self.pressure_scene(on)
        reserve=self.scheduler.reserve()
        self.assertTrue(self.scheduler.pressure_counts({**self.sample,"available":int(4.5*reserve),"pressure":{"memory":8.7}}))
        self.scheduler.policy["memory_pressure_headroom_factor"]=2
        stopped=[];self.scheduler.preempt_checks=lambda job_ids,job,trigger=None,recheck=None:stopped.append((list(job_ids),recheck()))
        self.sample.update(available=int(4.5*reserve));self.sample["pressure"]["memory"]=8.7
        for _ in range(2):
            self.scheduler.tick();self.time+=6
        self.assertEqual([],stopped)
        self.assertFalse(any(c["operation"]=="freeze"for c in self.runner.calls))
        self.assertEqual(("running","running"),(self.scheduler.rows["rel"]["state"],self.scheduler.rows["chk"]["state"]))
        # The same pressure under twice the reserve counts as before: the check is stopped, the re-read agrees.
        self.sample.update(available=int(1.5*reserve))
        for _ in range(2):
            self.scheduler.tick();self.time+=6
        self.assertEqual(["check"],stopped[0][0]);self.assertEqual("memory_pressure",stopped[0][1]["cause"])
        # 0 restores the old rule (pressure at any free memory).
        self.scheduler.policy["memory_pressure_headroom_factor"]=0
        self.assertTrue(self.scheduler.pressure_counts({**self.sample,"available":int(4.5*reserve)}))
        # The monitor kept the history in its own folder.
        lines=[m.json.loads(l)for l in (Path(self.root.name)/"scheduler"/"pressure.jsonl").read_text().splitlines()]
        self.assertEqual([False,False,True,True],[l["counts"]for l in lines])
        self.assertEqual(8.7,lines[0]["psi_some_avg10"]);self.assertIn("check:compile_test",lines[0]["phases"])

    def test_memory_pressure_never_parks_the_release_while_a_check_runs(self):
        on={**m.PRIORITY_OFF,"weight":8,"compiler_margin_percent":20}
        # preempt_checks off: the check is frozen, not the release (it used to be largest-memory first).
        self.pressure_scene(on)
        self.scheduler.tick()
        self.assertIn(self.scheduler.rows["chk"]["state"],{"parked","waiting_intervention"})
        self.assertEqual("running",self.scheduler.rows["rel"]["state"])
        self.tearDown();self.setUp()
        # preempt_checks on: the check is stopped and queued again instead, the release keeps running.
        self.pressure_scene({**on,"preempt_checks":True})
        stopped=[];triggers=[]
        self.scheduler.preempt_checks=lambda job_ids,job,trigger=None,recheck=None:(stopped.append((list(job_ids),job["job_id"])),triggers.append(trigger))
        self.scheduler.tick()
        self.assertEqual([(["check"],"release")],stopped)
        (trigger,)=triggers
        self.assertEqual(("pressure_controller","available_below_reserve"),(trigger["rule"],trigger["cause"]))
        self.assertEqual(int(.3*G),trigger["available_bytes"])
        for key in ("reserve_bytes","psi_some_avg10","psi_threshold_percent","psi_seconds","sampled_at"):self.assertIn(key,trigger)
        # The re-read at action time: still low gives a fresh trigger; recovered memory gives None (no stop).
        self.assertEqual("available_below_reserve",self.scheduler.pressure_recheck()["cause"])
        self.sample.update(available=6*G)
        self.assertIsNone(self.scheduler.pressure_recheck())
        self.assertEqual(("running","running"),(self.scheduler.rows["rel"]["state"],self.scheduler.rows["chk"]["state"]))
        self.assertFalse(any(c["operation"]=="freeze"for c in self.runner.calls))
        self.tearDown();self.setUp()
        # No check beside it (or the setting off): parking works as before, the release can be parked.
        self.pressure_scene(on,check=False)
        self.scheduler.tick()
        self.assertIn(self.scheduler.rows["rel"]["state"],{"parked","waiting_intervention"})

    def test_release_priority_setting_is_validated_and_live(self):
        config=module("config")
        self.assertEqual(config.release_priority({}),config.PRIORITY_OFF)
        self.assertEqual(config.release_priority({"release_priority":{"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20}})["weight"],8)
        self.assertIn("release_priority",config.LIVE_KEYS)
        good={"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20}
        for bad in ({**good,"weight":0},{**good,"preempt_checks":"yes"},{**good,"compiler_margin_percent":101},{"weight":8,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20},
                    {**good,"check_shares":1},{**good,"weight":"8"},{**good,"other_release_weight":33}):
            with self.assertRaisesRegex(ValueError,"release_priority"):config.release_priority({"release_priority":bad})
        defaults=config.defaults()
        self.assertEqual(defaults["scheduler"]["release_priority"],{"weight":8,"other_release_weight":4,"check_shares":128,"check_floor_millis":300,"preempt_checks":True,"compiler_margin_percent":20})
        # The default service account exists on the host, not in the broker's check container (which may not even
        # list its own uid): validation only needs a non-root account for service_account and source_owner.
        import pwd
        from unittest.mock import patch
        account=lambda name:pwd.struct_passwd((name,"x",997,997,"","/nonexistent","/usr/sbin/nologin"))   # webagent-build on the host
        with patch.object(config.pwd,"getpwnam",account):
            config.validate(defaults)
            defaults["scheduler"]["release_priority"]={**good,"weight":99}
            with self.assertRaisesRegex(ValueError,"release_priority"):config.validate(defaults)

    def test_checks_of_different_tasks_run_their_phases_side_by_side(self):
        # 12-21: check 5d6eaf99 (task combined-check) waited 521 s for its 9 s dependency step, "component_busy" on
        # engine-check, behind another task's check compiling for 497 s. Checks have their own output folders: only
        # the job pool (max_rust_checks) and memory/CPU admission bound them; the release engine still serializes.
        from unittest.mock import patch
        with patch.object(m.os,"cpu_count",return_value=11):
            self.sample.update(available=40*G,total=64*G);self.scheduler.tick()
            self.scheduler.profiles["engine:rust1.90:dependency"]=[176298394]*6
            def check(job_id,task):
                return {"job_id":job_id,"task_id":task,"operation":"check","artifact_component":"engine-check","lease_until":time.time()+60}
            self.scheduler.enter("long",check("e8bfea3f","root-split-t31"),"dependency","engine:rust1.90:dependency","engine",timeout=1)
            self.scheduler.attached("long","container")
            import threading
            probe=threading.Thread(target=self.scheduler.enter,args=("probe",check("5d6eaf99","combined-check"),"dependency",
                                   "engine:rust1.90:dependency","engine"),kwargs={"timeout":5},daemon=True)
            probe.start();probe.join(2)   # it used to wait for the other task's whole check (a stuck test, not a pass)
            self.assertIn("probe",self.scheduler.rows,"a check phase waited for another task's check")
            self.assertEqual(("engine-check","admitted"),(self.scheduler.rows["probe"]["component"],self.scheduler.rows["probe"]["state"]))
            # Two releases still never run engine phases at once.
            release=lambda job_id:{"job_id":job_id,"operation":"build_deploy","lease_until":time.time()+60}
            self.scheduler.enter("r1",release("r1"),"dependency","engine:rust1.90:dependency","engine",timeout=1)
            self.scheduler.attached("r1","container")
            second=release("r2")
            import threading
            waiter=threading.Thread(target=self.scheduler.enter,args=("r2",second,"dependency","engine:rust1.90:dependency","engine"),
                                    kwargs={"timeout":5},daemon=True)
            waiter.start();time.sleep(.6)
            self.assertNotIn("r2",self.scheduler.rows)
            self.assertEqual(("engine","component_busy"),(second["resource_waiting"]["resource"],second["resource_waiting"]["reason"]))
            with self.scheduler.condition:
                self.scheduler.rows["r1"]["state"]="finished";self.scheduler.condition.notify_all()
            waiter.join(5)
            self.assertEqual("admitted",self.scheduler.rows["r2"]["state"])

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
