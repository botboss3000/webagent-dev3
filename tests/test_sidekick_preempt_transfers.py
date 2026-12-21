"""K1 (12-20): a pre-emption (cancel) or a stale takeover (begin) ends the old holder's in-flight transfers before
it frees the sidekick, so a transfer still writing source or crates can never overlap the next job's."""
import importlib.util,json,os,subprocess,sys,tempfile,time,unittest,uuid
from pathlib import Path
from unittest import mock
SIDEKICK=Path(__file__).resolve().parents[1]/"build-service/sidekick.py"
GRANDCHILD='''
import importlib.util,subprocess,sys,time
spec=importlib.util.spec_from_file_location("sidekick",sys.argv[1]);sidekick=importlib.util.module_from_spec(spec);spec.loader.exec_module(sidekick)
sidekick.require(sys.argv[2])
child=subprocess.Popen([sys.executable,"-c","import time;time.sleep(60)"])   # like docker load or a phase's docker client
print("registered",child.pid,flush=True)
time.sleep(60)
'''
CHILD='''
import importlib.util,sys,time
spec=importlib.util.spec_from_file_location("sidekick",sys.argv[1]);sidekick=importlib.util.module_from_spec(spec);spec.loader.exec_module(sidekick)
sidekick.require(sys.argv[2])
print("registered",flush=True)
time.sleep(60)   # a sync-source or put-cargo still writing
'''


class TransferTests(unittest.TestCase):
    def setUp(self):
        self.state=tempfile.mkdtemp();os.environ["BROKER_SIDEKICK_STATE"]=self.state
        spec=importlib.util.spec_from_file_location("sidekick_k1",SIDEKICK);self.sk=importlib.util.module_from_spec(spec);spec.loader.exec_module(self.sk)
        self.addCleanup(lambda:os.environ.pop("BROKER_SIDEKICK_STATE",None))
        self.job=str(uuid.uuid4());self.sk.write_json(self.sk.LOCK,{"job_id":self.job,"at":time.time()})
    def transfer(self,job):
        child=subprocess.Popen([sys.executable,"-c",CHILD,str(SIDEKICK),job],stdout=subprocess.PIPE,text=True,env={**os.environ})
        self.addCleanup(lambda:child.poll()is None and child.kill())
        self.assertEqual(child.stdout.readline().strip(),"registered");return child
    def test_cancel_ends_an_in_flight_transfer_before_it_frees_the_sidekick(self):
        child=self.transfer(self.job)
        with mock.patch.object(self.sk,"kill_containers"),mock.patch("builtins.print")as out:
            self.sk.cmd_cancel([self.job])
        # The writer is gone when cancel returns, and the hold with it.
        self.assertIsNotNone(child.poll());self.assertFalse(self.sk.LOCK.exists())
        self.assertEqual(json.loads(out.call_args[0][0]),{"ended_transfers":1})
        # A transfer of that job starting afterwards is refused.
        refused=subprocess.run([sys.executable,"-c",CHILD,str(SIDEKICK),self.job],capture_output=True,text=True,env={**os.environ},timeout=30)
        self.assertNotEqual(refused.returncode,0);self.assertIn("does not hold",refused.stderr)
    def test_cancel_also_ends_the_processes_a_transfer_started(self):
        """K10: the whole process tree of an in-flight transfer ends, not only the recorded process."""
        parent=subprocess.Popen([sys.executable,"-c",GRANDCHILD,str(SIDEKICK),self.job],stdout=subprocess.PIPE,text=True,env={**os.environ})
        self.addCleanup(lambda:parent.poll()is None and parent.kill())
        word,pid=parent.stdout.readline().split();self.assertEqual(word,"registered");pid=int(pid)
        self.addCleanup(lambda:self.sk.process_start(pid)and os.kill(pid,9))
        with mock.patch.object(self.sk,"kill_containers"),mock.patch("builtins.print"):
            self.sk.cmd_cancel([self.job])
        self.assertIsNotNone(parent.poll())
        deadline=time.monotonic()+5
        while self.sk.process_start(pid)is not None and time.monotonic()<deadline:time.sleep(.05)
        state=(Path("/proc")/str(pid)/"stat")
        self.assertTrue(not state.exists()or state.read_text().split(") ")[1].startswith("Z"))
    def test_a_stale_takeover_ends_the_old_holders_transfers_too(self):
        child=self.transfer(self.job)
        self.sk.write_json(self.sk.LOCK,{"job_id":self.job,"at":time.time()-10**6})  # stale
        other=str(uuid.uuid4())
        with mock.patch.object(self.sk,"kill_containers"),mock.patch.object(self.sk,"accepting",return_value=True),\
             mock.patch.object(self.sk,"free_bytes",return_value=10**15),mock.patch("builtins.print"):
            self.sk.cmd_begin([other])
        self.assertIsNotNone(child.poll());self.assertTrue(self.sk.held(other))


if __name__=="__main__":unittest.main()
