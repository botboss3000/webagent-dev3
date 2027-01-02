"""Host authority regressions for idle recovery and drop-in lifecycle."""
import importlib.util,json,sys,tempfile,unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"build-service"))
spec=importlib.util.spec_from_file_location("boot_host",ROOT/"build-service/boot_host.py")
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
class FakeDocker:
    def __init__(self,names):
        self.state={n:{"exists":True,"id":n+"-generation","running":True,"restarting":False,"started":"first","health":"healthy"} for n in names};self.effects=[]
    def inspect(self,name):return dict(self.state[name])
    def action(self,name,operation,expected):
        if self.state[name]!=expected:raise RuntimeError("Changed generation")
        self.effects.append((name,operation));self.state[name]["running"]=operation!="stop";self.state[name]["health"]="starting"
class FakeEngine:
    def __init__(self):self.available=True;self.revision="fixture";self.control_revision=0;self.identity=("a"*64,"0.1.0");self.requests=[];self.required=True
    def adopt(self):return self.available
    def retire(self):pass
    def plan(self,r):
        self.requests.append(r);actions=[];times=[]
        for i,s in enumerate(r["services"]):
            if not s["eligible"]:continue
            if s["state"]=="stopped" or s["state"]=="running" and s["unhealthy"]:
                if s["safe_after_ms"]>r["now_ms"]:times.append(s["safe_after_ms"])
                else:actions.append({"index":i,"operation":"start" if s["state"]=="stopped" else "restart"})
        return {"version":1,"actions":actions,"next_deadline_ms":min(times) if times else None}
class BootTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        root=Path(self.tmp.name)
        self.cfg={"api_container":"webagent-dev-v3","loop_container":"webagent-dev-v3-loop","state_root":str(root/"jobs")}
        (root/"jobs").mkdir()
        self.names=[self.cfg[k] for k in ("api_container","loop_container")]
        self.docker=FakeDocker(self.names);self.engine=FakeEngine();self.host=m.Host(self.cfg,root/"host",self.docker,self.engine)
    def test_shared_deployment_lease_fences_recovery(self):
        import fcntl,os
        name=self.names[0];self.docker.state[name]["running"]=False
        fd=os.open(self.host.lock_path,os.O_RDONLY)
        try:
            fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB);self.host.reconcile(100)
            self.assertEqual(self.docker.effects,[])
            self.assertFalse(self.host.state["services"][name]["uncertain"])
        finally:os.close(fd)
        self.host.reconcile(101);self.assertEqual(self.docker.effects,[(name,"start")])
    def test_log_churn_does_not_refresh_healthy_host(self):
        self.host.reconcile(100)
        self.assertFalse(self.host.needs_job_refresh())
        self.docker.state[self.names[0]]["health"]="unhealthy"  # a fault inside its grace stays pending
        (Path(self.cfg["state_root"])/"job.json").write_text(json.dumps({"job_id":"fixture","status":"running"}))
        self.host.reconcile(101);self.assertTrue(self.host.state["pending"])
        self.assertTrue(self.host.needs_job_refresh())
        self.assertEqual(self.docker.effects,[])
    def test_boolean_plan_version_is_rejected(self):
        self.engine.plan=lambda r:{"version":True,"actions":[],"next_deadline_ms":None}
        self.host.reconcile(100);self.assertTrue(self.host.paused)
    def test_healthy_is_totally_blocked(self):
        self.host.reconcile(100);self.assertIsNone(self.host.deadline);self.assertFalse(self.host.state["pending"]);self.assertEqual(self.docker.effects,[])
    def test_stopped_desired_starts(self):
        self.docker.state[self.names[0]]["running"]=False
        self.host.reconcile(100);self.assertEqual(self.docker.effects,[(self.names[0],"start")])
    def test_native_restarting_is_left_to_docker(self):
        self.docker.state[self.names[0]].update(running=False,restarting=True)
        self.host.reconcile(100);self.assertEqual(self.docker.effects,[]);self.assertIsNone(self.host.deadline)
    def test_withdrawal_retains_input_and_selective_restore(self):
        # The second service is withheld once as not desired and once as uncertain.
        for field,value in (("desired",False),("uncertain",True)):
            with self.subTest(field=field):
                self.setUp()
                for name in self.names:self.docker.state[name]["running"]=False
                self.host.state["services"][self.names[1]][field]=value
                self.engine.available=False;self.host.reconcile(100)
                self.assertTrue(self.host.state["pending"]);self.assertTrue(self.host.paused);self.assertEqual(self.docker.effects,[])
                self.engine.available=True;self.host.reconcile(101)
                self.assertEqual(self.docker.effects,[(self.names[0],"start")])
    def test_manual_stop_persists_across_host_restart(self):
        name=self.names[0];self.host.manual(name,"stop")
        restored=m.Host(self.cfg,self.host.home,self.docker,self.engine);restored.reconcile(100)
        self.assertFalse(restored.state["services"][name]["desired"]);self.assertEqual(self.docker.effects,[(name,"stop")])
    def test_a_stopped_container_that_runs_again_is_recovered_again(self):
        # 2027-01-02 (#1090): a release started the app again 25 minutes after a Stop, and recovery stayed off for over an hour.
        name=self.names[0];rt=lambda:self.host.state["services"][name];self.host.manual(name,"stop");self.host.reconcile(100)
        self.assertFalse(rt()["desired"])
        self.docker.state[name]={"exists":False};self.host.reconcile(200);self.assertFalse(rt()["desired"])  # being replaced
        self.docker.state[name]={"exists":True,"id":"new","running":True,"restarting":False,"started":"second","health":"starting"}
        self.host.reconcile(300)
        self.assertTrue(rt()["desired"]);self.assertEqual(self.host.recovery()["services"][name]["state"],"on")
        self.assertEqual(json.loads(self.host.log.path.read_text().splitlines()[-1])["action"],"switched on")
        self.docker.effects.clear();self.docker.state[name]["running"]=False;self.host.reconcile(400)
        self.assertEqual(self.docker.effects,[(name,"start")])  # and it is repaired again
    def test_the_run_a_failed_stop_left_behind_is_not_a_new_start(self):
        name=self.names[0];rt=self.host.state["services"][name]
        def fails(*_):raise RuntimeError("Docker effect failed or uncertain")
        self.docker.action=fails
        with self.assertRaises(RuntimeError):self.host.manual(name,"stop")
        self.host.reconcile(100);self.assertFalse(rt["desired"])
        self.docker.state[name]["started"]="second";self.host.reconcile(200);self.assertEqual((rt["desired"],rt["uncertain"]),(True,False))
    def test_a_stop_recorded_before_this_rule_counts_when_it_finished(self):
        name=self.names[0];rt=self.host.state["services"][name];rt.update(desired=False,uncertain=True);self.host.reconcile(100)
        self.assertFalse(rt["desired"]);rt["uncertain"]=False;self.host.reconcile(200);self.assertTrue(rt["desired"])
    def test_manual_actions_ignore_queued_jobs_and_checks(self):
        jobs=Path(self.cfg["state_root"])
        (jobs/"q.json").write_text(json.dumps({"job_id":"queued-release","status":"queued","operation":"build_deploy"}))
        (jobs/"c.json").write_text(json.dumps({"job_id":"running-check","status":"running","operation":"check"}))
        self.host.manual(self.names[0],"stop");self.assertEqual(self.docker.effects,[(self.names[0],"stop")])
        (jobs/"q.json").write_text(json.dumps({"job_id":"queued-release","status":"queued","operation":"build_deploy"}))
        self.docker.state[self.names[0]]["running"]=False;self.host.reconcile(100)
        self.assertEqual(self.docker.effects,[(self.names[0],"stop")])  # stopped by an administrator: recovery stays off
        self.assertEqual(self.host.recovery()["services"][self.names[0]]["state"],"off")
    def test_manual_action_waits_for_a_deploy_holding_the_lease(self):
        import fcntl,os
        (Path(self.cfg["state_root"])/"d.json").write_text(json.dumps({"job_id":"deploying-job","status":"running","operation":"build_deploy"}))
        fd=os.open(self.host.lock_path,os.O_RDONLY)
        try:
            fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
            with self.assertRaisesRegex(ValueError,"deploying \\(job deployin\\)"):self.host.manual(self.names[0],"stop")
        finally:os.close(fd)
        self.assertEqual(self.docker.effects,[])
    def test_a_deploy_starting_during_a_manual_action_waits(self):
        import fcntl,os
        seen=[]
        def action(name,operation,expected):
            fd=os.open(self.host.lock_path,os.O_RDONLY)
            try:
                try:fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB);seen.append("deploy got the lease")
                except BlockingIOError:seen.append("deploy waits")
            finally:os.close(fd)
        self.docker.action=action;self.host.manual(self.names[0],"restart")
        self.assertEqual(seen,["deploy waits"])
        fd=os.open(self.host.lock_path,os.O_RDONLY)
        try:fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
        finally:os.close(fd)
    def test_generation_change_is_uncertain_and_never_retried(self):
        name=self.names[0];self.docker.state[name]["running"]=False
        def raced(name,operation,expected):raise RuntimeError("Changed generation")
        self.docker.action=raced;self.host.reconcile(100);self.host.reconcile(200)
        self.assertTrue(self.host.state["services"][name]["uncertain"]);self.assertFalse(self.engine.requests[-1]["services"][0]["eligible"])
    def test_jobs_do_not_fence_recovery(self):
        jobs=Path(self.cfg["state_root"])
        (jobs/"q.json").write_text(json.dumps({"job_id":"queued","status":"queued","operation":"build_deploy"}))
        (jobs/"c.json").write_text(json.dumps({"job_id":"check","status":"running","operation":"check"}))
        self.docker.state[self.names[0]]["running"]=False;self.host.reconcile(100)
        self.assertEqual(self.docker.effects,[(self.names[0],"start")])
    def test_running_job_lengthens_unhealthy_grace(self):
        from unittest.mock import patch
        jobs=Path(self.cfg["state_root"]);name=self.names[0]
        for loaded,grace in ((False,45000),(True,180000),("unreadable",180000)):
            with self.subTest(loaded=loaded):
                for f in jobs.glob("*.json"):f.unlink()
                if loaded is True:(jobs/"r.json").write_text(json.dumps({"job_id":"r","status":"running","operation":"check"}))
                if loaded=="unreadable":(jobs/"r.json").write_text("{")
                self.docker.state[name].update(running=True,health="unhealthy");self.host.state["services"][name].update(unhealthy_since=None,attempts=[],after=0)
                with patch.object(m.time,"time",return_value=1000.0):self.host.reconcile(100)
                self.assertEqual(self.docker.effects,[])
                self.assertEqual(self.engine.requests[-1]["services"][0]["safe_after_ms"],100+grace)
    def test_healthy_event_reads_no_job_receipts(self):
        # 12-22: every container event parsed 1.9 GB of receipts while the broker's status read waited 2 s.
        from unittest.mock import patch
        (Path(self.cfg["state_root"])/"r.json").write_text(json.dumps({"job_id":"r","status":"running","operation":"check"}))
        with patch.object(self.host,"loaded",side_effect=AssertionError("receipts read for a healthy service")):self.host.reconcile(100)
    def test_receipts_are_parsed_again_only_when_changed_and_newest_first(self):
        import os
        from unittest.mock import patch
        jobs=Path(self.cfg["state_root"])
        for i in range(5):
            path=jobs/f"{i}.json";path.write_text(json.dumps({"job_id":f"old{i}","status":"completed","operation":"check"}));os.utime(path,(i+1,i+1))
        self.assertFalse(self.host.loaded());real=json.loads;parsed=[]
        def counted(raw,*a,**k):value=real(raw,*a,**k);parsed.append(value["job_id"]);return value
        with patch.object(m.json,"loads",side_effect=counted):
            self.assertFalse(self.host.loaded());self.assertEqual(parsed,[])
            (jobs/"0.json").write_text(json.dumps({"job_id":"deploy987654","status":"running","operation":"build_deploy"}))
            self.assertTrue(self.host.loaded());self.assertEqual(self.host.deploying(),"job deploy98");self.assertEqual(parsed,["deploy987654"])
        (jobs/"0.json").unlink();self.assertFalse(self.host.loaded());self.assertNotIn("0.json",self.host.receipt_cache)
    def test_held_lease_shows_waiting_with_the_job(self):
        import fcntl,os
        (Path(self.cfg["state_root"])/"d.json").write_text(json.dumps({"job_id":"deploy123456","status":"running","operation":"build_deploy"}))
        self.docker.state[self.names[0]]["running"]=False
        fd=os.open(self.host.lock_path,os.O_RDWR|os.O_CREAT)
        try:
            fcntl.flock(fd,fcntl.LOCK_EX);self.host.reconcile(100)
            self.assertEqual(self.docker.effects,[])
            snap=json.loads((self.host.home/"adoption.json").read_text())["recovery"]
            self.assertEqual(snap["state"],"waiting");self.assertIn("job deploy12",snap["reason"])
        finally:os.close(fd)
    def test_stop_between_plan_and_recovery_is_not_an_attempt(self):
        name=self.names[0];self.docker.state[name]["running"]=False;plan=self.engine.plan
        def stopped_meanwhile(r):
            self.host.state["services"][name]["desired"]=False  # an administrator Stop lands here
            return plan(r)
        self.engine.plan=stopped_meanwhile;self.host.reconcile(100)
        rt=self.host.state["services"][name]
        self.assertEqual((self.docker.effects,rt["attempts"],rt["uncertain"]),([],[],False))
    def test_recovery_state_guarded_and_paused(self):
        name=self.names[0];self.host.reconcile(100)
        self.assertEqual(self.host.recovery()["state"],"on")
        self.host.state["services"][name]["attempts"]=[m.time.time()*1000]*3
        self.assertEqual(self.host.recovery()["state"],"guarded")
        self.engine.available=False;self.host.reconcile(200)
        self.assertEqual(self.host.recovery()["state"],"paused")
    def test_healthy_restart_forgery_rejected(self):
        self.engine.plan=lambda r:{"version":1,"actions":[{"index":0,"operation":"restart"}],"next_deadline_ms":None}
        self.host.reconcile(100);self.assertTrue(self.host.paused);self.assertEqual(self.docker.effects,[])
    def test_excluded_names_cannot_be_controlled(self):
        for name in ["webagent","webagent-dev-v2","webagent-dev"]:
            with self.assertRaises(ValueError):self.host.manual(name,"start")
        self.assertEqual(self.docker.effects,[])
    def test_unhealthy_has_real_grace_deadline(self):
        self.docker.state[self.names[0]]["health"]="unhealthy";self.host.reconcile(100)
        self.assertGreater(self.host.deadline,100);self.assertEqual(self.docker.effects,[])
class ActionLogTests(unittest.TestCase):
    """2027-01-02: the app was stopped at night and nothing recorded who or what had done it."""
    def setUp(self):
        BootTests.setUp(self);self.proc=Path(self.tmp.name)/"proc";self.proc.mkdir();self.name=self.names[0]
        real=m.PROC;m.PROC=self.proc;self.addCleanup(setattr,m,"PROC",real)
    def add(self,pid,parent,argv,device=0,name="fixture",unit="session-9.scope"):
        root=self.proc/str(pid);root.mkdir();(root/"cmdline").write_bytes("\0".join(argv).encode()+b"\0")
        (root/"stat").write_text(f"{pid} ({name}) S {parent} 1 1 {device} 1");(root/"cgroup").write_text("0::/user.slice/"+unit+"\n")
    def lines(self):return [json.loads(line) for line in (self.host.home/"actions.jsonl").read_text().splitlines()]
    def test_a_stop_from_the_servers_screen_is_named(self):
        self.add(1,0,["/sbin/init"]);self.add(50,1,["bash","/usr/local/bin/webagent-boot-dashboard"],device=1025)
        self.add(51,50,["/home/ar/.venv/bin/python","/home/ar/webagent-boot/app.py","--key","private-value"],device=1025)
        self.host.manual(self.name,"stop",m.origin(51))
        entry=self.lines()[-1]
        self.assertEqual((entry["kind"],entry["container"],entry["action"],entry["result"]),("control",self.name,"stop","done"))
        self.assertEqual(entry["from"]["text"],"app.py on the server's own screen (tty1)")
        self.assertEqual(entry["from"]["programs"],["app.py","webagent-boot-dashboard","init"])
        self.assertNotIn("private-value",(self.host.home/"actions.jsonl").read_text())
        # The Builds page's reason says it too, also after the boot host starts again.
        restored=m.Host(self.cfg,self.host.home,self.docker,self.engine)
        reason=restored.recovery()["services"][self.name]["reason"]
        self.assertRegex(reason,r"^stopped by an administrator at \d{4}-.*, from app.py on the server's own screen \(tty1\)$");self.assertLess(len(reason),200)
    def test_a_remote_login_is_named_by_its_address(self):
        self.add(60,0,["tailscaled","be-child","ssh","--remote-user=someone","--remote-ip=100.1.2.3","--cmd=python3 - private-value"])
        self.add(61,60,["python3","-c","print('/private-value.py')"])
        found=m.origin(61)
        self.assertEqual((found["text"],found["address"]),("python3 in a login from 100.1.2.3","100.1.2.3"));self.assertNotIn("private",json.dumps(found))
        self.assertEqual(m.origin(999)["text"],"a process that had already ended")
    def test_refused_and_failed_controls_are_logged_and_still_raise(self):
        with self.assertRaises(ValueError):self.host.manual("webagent","stop")
        def broken(*_):raise RuntimeError("Docker effect failed or uncertain")
        self.docker.action=broken
        with self.assertRaises(RuntimeError):self.host.manual(self.name,"restart")
        self.assertEqual([e["result"] for e in self.lines()],["refused: Boot control denied","failed: Docker effect failed or uncertain"])
    def test_a_plain_docker_command_and_the_lock_holder_are_named(self):
        self.add(70,1,["python3","/releases/x/host.py"],unit="build.service");self.add(71,70,["docker","stop","--time","2",self.name])
        self.add(72,1,["docker","logs",self.name]);self.add(73,1,["docker","stop","another"])
        (self.proc/"locks").write_text("1: POSIX  ADVISORY  WRITE 5 00:01:1 0 EOF\n2: FLOCK  ADVISORY  WRITE 70 fd:01:%d 0 EOF\n"%self.host.lock_path.stat().st_ino)
        event={"Action":"kill","Actor":{"ID":"abcdef1234567890","Attributes":{"name":self.name,"signal":"15","label":"private-value"}}}
        self.host.container_changed(event)
        entry=self.lines()[-1]
        self.assertEqual((entry["event"],entry["signal"],entry["command"]["text"],entry["command"]["programs"]),("kill","15","docker stop in session-9.scope",["docker stop","host.py"]))
        self.assertEqual(entry["lock_held_by"],"host.py in build.service");self.assertNotIn("private-value",json.dumps(entry))
        (self.proc/"71/cmdline").write_bytes(b"docker\0stop\0abcdef12\0");self.assertEqual(m.docker_client(self.name,"abcdef1234567890")["pid"],71)
        # A program that talks to Docker itself cannot be named; the event is logged all the same.
        (self.proc/"71/cmdline").write_bytes(b"");(self.proc/"locks").write_text("");self.host.container_changed(event)
        self.assertIsNone(self.lines()[-1]["command"]);self.assertNotIn("lock_held_by",self.lines()[-1])
    def test_a_change_read_late_has_its_own_time_and_blames_nobody(self):
        self.add(80,1,["python3","/releases/x/host.py"],unit="build.service");self.add(81,80,["docker","rm","-f",self.name])
        (self.proc/"locks").write_text("1: FLOCK  ADVISORY  WRITE 80 fd:01:%d 0 EOF\n"%self.host.lock_path.stat().st_ino)
        event=lambda action,ago:{"Action":action,"timeNano":m.time.time_ns()-ago*10**9,"Actor":{"ID":"abcdef12","Attributes":{"name":self.name}}}
        self.host.container_changed(event("stop",25));entry=self.lines()[-1]
        late=(m.datetime.datetime.fromisoformat(entry["at"])-m.datetime.datetime.fromisoformat(entry["happened"])).total_seconds()
        self.assertTrue(24<late<30,late);self.assertFalse({"command","lock_held_by"}&set(entry))
        self.host.container_changed(event("destroy",0));entry=self.lines()[-1]
        self.assertEqual((entry["command"]["text"],entry["lock_held_by"]),("docker rm in session-9.scope","host.py in build.service"))
    def test_automatic_recovery_is_logged(self):
        self.docker.state[self.name]["running"]=False;self.host.reconcile(100)
        entry=self.lines()[-1];self.assertEqual((entry["kind"],entry["action"],entry["result"],entry["was"]["running"]),("recovery","start","done",False))
    def test_the_log_is_bounded_and_never_stops_an_action(self):
        log=self.host.log;log.BYTES=10;log.write(kind="a");log.write(kind="b")
        self.assertEqual([e["kind"] for e in self.lines()],["b"]);self.assertIn('"a"',(self.host.home/"actions.jsonl.1").read_text())
        log.path=self.host.home/"missing/actions.jsonl";self.host.manual(self.name,"stop");self.assertEqual(self.docker.effects,[(self.name,"stop")])
    def test_the_event_stream_logs_changes_and_wakes_only_as_before(self):
        from unittest.mock import MagicMock,patch
        event=lambda action,name,at:json.dumps({"Action":action,"timeNano":at,"Actor":{"ID":"i","Attributes":{"name":name}}}).encode()+b"\n"
        stream=[event("kill",self.name,1),event("stop",self.name,2),event("stop",self.name,2),event("health_status: healthy",self.name,3),event("die",self.name+"-worker",4),event("stop","another",5),b""]
        response=MagicMock(status=200);response.readline.side_effect=stream;connection=MagicMock();connection.getresponse.return_value=response
        seen=[];wakes=[];docker=m.Docker(self.names)
        class Stop(Exception):pass
        with patch.object(docker,"connection",return_value=connection),patch.object(m.time,"sleep",side_effect=Stop),self.assertRaises(Stop):
            docker.watch(lambda:wakes.append(1),lambda e:seen.append((e["Action"],e["Actor"]["Attributes"]["name"]) if "Actor" in e else e["Action"]))
        self.assertEqual(seen,["watching",("kill",self.name),("stop",self.name),("die",self.name+"-worker"),"not watching"])
        self.assertEqual(len(wakes),5)  # connected, stop twice, health, stream lost
    def test_a_stop_while_the_event_stream_was_down_is_read_afterwards_and_logged_once(self):
        from unittest.mock import MagicMock,patch
        event=lambda action,at:json.dumps({"Action":action,"timeNano":at,"Actor":{"ID":"i","Attributes":{"name":self.name}}}).encode()+b"\n"
        response=MagicMock(status=200);response.readline.side_effect=[event("start",1),b"",OSError("down"),event("start",1),event("stop",2),b""]
        connection=MagicMock();connection.getresponse.side_effect=[response,OSError("refused"),response,response];docker=m.Docker(self.names)
        class Stop(Exception):pass
        clock=iter([1000,1100,1200,1300])  # the first connection, then each loss
        with patch.object(docker,"connection",return_value=connection),patch.object(m.time,"time",lambda:next(clock)),\
                patch.object(m.time,"sleep",side_effect=[None,None,None,Stop]),self.assertRaises(Stop):
            docker.watch(lambda:None,self.host.container_changed)
        asked=[c.args[1].partition("since=")[2].partition("&")[0] for c in connection.request.call_args_list]
        self.assertEqual(asked,["998","1098","1098","1198"])
        self.assertEqual([e["event"] for e in self.lines()],["watching","start","not watching","watching","not watching","watching","stop","not watching"])
    def test_a_rewritten_process_title_gives_only_the_program(self):
        self.assertEqual(m.program(["sshd-session: name@pts/3"]),"sshd-session");self.assertEqual(m.program(["/opt/server --key=private-value"]),"server")

class NetworkTests(unittest.TestCase):
    def observe(self,mode="bridge",networks=None,bindings=None,ports=None,running=True):
        from unittest.mock import MagicMock,patch
        value={"Id":"fixed","State":{"Running":running,"Restarting":False,"StartedAt":"first","Health":{"Status":"healthy"}},
            "HostConfig":{"NetworkMode":mode,"PortBindings":bindings or {}},
            "NetworkSettings":{"Networks":networks or {},"Ports":ports or {}}}
        peer=MagicMock();peer.getresponse.return_value.status=200
        peer.getresponse.return_value.read.return_value=json.dumps(value).encode()
        d=m.Docker(["api"])
        with patch.object(d,"connection",return_value=peer):return d.inspect("api")
    def test_healthy_process_without_bridge_is_unhealthy(self):
        value=self.observe();self.assertEqual(value["health"],"unhealthy");self.assertTrue(value["bridge_missing"])
    def test_missing_published_port_is_unhealthy(self):
        value=self.observe(networks={"bridge":{"IPAddress":"172.17.0.2"}},bindings={"8080/tcp":[{"HostIp":"100.112.23.15","HostPort":"8081"}]})
        self.assertTrue(value["network_fault"]);self.assertFalse(value["bridge_missing"])
    def test_complete_ingress_is_healthy_and_none_network_is_valid(self):
        ports={"8080/tcp":[{"HostIp":"100.112.23.15","HostPort":"8081"}]}
        self.assertEqual(self.observe(networks={"bridge":{"IPAddress":"172.17.0.2"}},bindings=ports,ports=ports)["health"],"healthy")
        self.assertFalse(self.observe(mode="none")["network_fault"])
    def test_repair_is_fixed_target_and_generation_fenced(self):
        from unittest.mock import MagicMock,patch
        d=m.Docker(["api"]);before=self.observe();after={**before,"bridge_missing":False,"network_fault":False,"health":"healthy"}
        connect=MagicMock();connect.getresponse.return_value.status=200
        restart=MagicMock();restart.getresponse.return_value.status=204
        with patch.object(d,"inspect",side_effect=[before,after]),patch.object(d,"connection",side_effect=[connect,restart]):d.action("api","restart",before)
        self.assertEqual(connect.request.call_args.args[:2],("POST","/networks/bridge/connect"))
        self.assertEqual(json.loads(connect.request.call_args.kwargs["body"]),{"Container":"fixed"})
        self.assertEqual(restart.request.call_args.args[1],"/containers/fixed/restart?t=10")
        with patch.object(d,"inspect",return_value={**before,"id":"new"}),patch.object(d,"connection") as connection:
            with self.assertRaises(RuntimeError):d.action("api","restart",before)
            connection.assert_not_called()
    def test_stopped_container_uses_normal_start_without_network_repair(self):
        from unittest.mock import MagicMock,patch
        before=self.observe(running=False)
        self.assertFalse(before["bridge_missing"]);self.assertFalse(before["network_fault"])
        d=m.Docker(["api"]);peer=MagicMock();peer.getresponse.return_value.status=204
        with patch.object(d,"inspect",return_value=before),patch.object(d,"connection",return_value=peer):d.action("api","start",before)
        self.assertEqual(peer.request.call_count,1)
        self.assertEqual(peer.request.call_args.args[1],"/containers/fixed/start?t=10")
    def test_failed_connect_remains_uncertain_without_restart(self):
        from unittest.mock import MagicMock,patch
        d=m.Docker(["api"]);before=self.observe();peer=MagicMock();peer.getresponse.return_value.status=500
        with patch.object(d,"inspect",return_value=before),patch.object(d,"connection",return_value=peer):
            with self.assertRaises(RuntimeError):d.action("api","restart",before)
        self.assertEqual(peer.request.call_count,1)
class LeaseHoldersTests(unittest.TestCase):
    """Automatic and manual boot recovery are fenced by effects.lock alone, so every build-service call
    that stops, starts, renames, removes, kills or updates a container is listed here with why it cannot
    race them. A new one fails this test until it is reviewed: hold boot_effect_lease, or say why not."""
    KNOWN={
        # Deploy, automatic restore and worker/browser sync: called only inside the deploy's lease
        # (host.py boot_guard) or operator recovery / UI publication, which take it themselves.
        ("host.py","stop","stop"),("host.py","start","start"),("host.py","rename","rename"),("host.py","remove","rm"),
        # Live limit change at broker start: no restart, health unaffected.
        ("host.py","apply_capacity","update"),
        # The job's own build/check/test containers, never the app containers.
        ("host.py","guard","stop"),("host.py","workspace_task","stop"),("host.py","workspace_task","rm"),
        ("host.py","_remove_job_containers","rm"),("host.py","compiler_runtime","rm"),("host.py","core_compile_inputs","rm"),
        ("host.py","preflight_runtime_mounts","rm"),("host.py","runtime_mount_check","rm"),("host.py","prepare_app_runtime","rm"),("host.py","index_command","start"),
        ("host.py","retain_ui_test_runtime","start"),("executor.py","_packager","start"),("executor.py","_phase_workload","start"),
        ("executor.py","wait_name_free","rm"),("executor.py","stop_early","kill"),("performance.py","kill","rm"),
        ("sidekick.py","cmd_run","kill"),("sidekick.py","cmd_run","rm"),("sidekick.py","cmd_run","start"),("sidekick.py","kill_containers","rm"),
        ("sidekick.py","run_installers","kill"),("sidekick.py","run_installers","rm"),("sidekick.py","run_installers","start"),
        ("sidekick.py","ui_slot","rm"),("sidekick.py","cmd_ui","kill"),("sidekick.py","cmd_ui","rm"),("sidekick.py","cmd_ui","start"),
        ("host_helper.py","boot_extract","rm"),
        # The install front check's own uniquely named container (webagent-front-check-<tree>), removed before its
        # run and on timeout inside the install trial, plus any leftover webagent-front-check-<hex> container of a
        # trial killed from outside; never an app container. Assumes front checks never run at once (the host
        # helper runs installs and their trials one at a time under its install.lock, host_helper.py supervise), since each
        # run removes every front-check container it finds.
        ("lifecycle.py","front_clear","rm"),
        # Rollback inside reconfigure.apply's effects_lease (tests/test_reconfiguration.py EffectsLeaseTests).
        ("reconfigure.py","apply","rm"),
        # Not under the lease, reviewed: Host Admin container_restart (an approved host request).
        ("host_helper.py","execute","restart"),
    }
    def test_container_changing_calls_are_reviewed(self):
        import ast
        verbs={"stop","restart","kill","rename","rm","start","update","pause"};found=set()
        for f in sorted((ROOT/"build-service").glob("*.py")):
            for fn in ast.walk(ast.parse(f.read_text())):
                if not isinstance(fn,(ast.FunctionDef,ast.AsyncFunctionDef)):continue
                for node in ast.walk(fn):
                    if (isinstance(node,ast.List) and len(node.elts)>=2 and all(isinstance(e,ast.Constant) for e in node.elts[:2])
                            and node.elts[0].value=="docker" and node.elts[1].value in verbs):
                        found.add((f.name,fn.name,node.elts[1].value))
        self.assertEqual(sorted(found-self.KNOWN),[],"new container-changing docker call: hold boot_effect_lease or list it with why")
if __name__=="__main__":unittest.main()
