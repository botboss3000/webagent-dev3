"""Sidekick state files written by several processes at once (the suite and the core-features check) never share
a temporary file: every write lands whole and none fails (job 2833a950 fell back on a shared status.new)."""
import json,os,subprocess,sys,tempfile,unittest
from pathlib import Path
SIDEKICK=Path(__file__).resolve().parents[1]/"build-service/sidekick.py"
WRITER='''
import importlib.util,sys,time
spec=importlib.util.spec_from_file_location("sidekick",sys.argv[1]);sidekick=importlib.util.module_from_spec(spec);spec.loader.exec_module(sidekick)
for n in range(300):
    sidekick.status(state="running",job_id="j",stage="test",writer=sys.argv[2],n=n)
    sidekick.write_json(sidekick.LOCK,{"job_id":"j","at":time.time(),"writer":sys.argv[2]})
'''


class ConcurrentWriteTests(unittest.TestCase):
    def test_concurrent_processes_write_whole_files_and_never_fail(self):
        with tempfile.TemporaryDirectory()as state:
            env={**os.environ,"BROKER_SIDEKICK_STATE":state}
            writers=[subprocess.Popen([sys.executable,"-c",WRITER,str(SIDEKICK),str(i)],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)for i in range(6)]
            for writer in writers:
                out,err=writer.communicate(timeout=120)
                self.assertEqual(writer.returncode,0,err[-2000:])
            for name in ("status.json","job.lock"):
                value=json.loads((Path(state)/name).read_text())
                self.assertEqual(value["job_id"],"j")
            # No temporary file is left behind.
            self.assertEqual(sorted(p.name for p in Path(state).iterdir()),["job.lock","status.json"])
    def test_a_failed_write_leaves_no_temporary_file(self):
        import importlib.util
        os.environ["BROKER_SIDEKICK_STATE"]=tempfile.mkdtemp()
        try:
            spec=importlib.util.spec_from_file_location("sidekick_race",SIDEKICK);sidekick=importlib.util.module_from_spec(spec);spec.loader.exec_module(sidekick)
            target=Path(os.environ["BROKER_SIDEKICK_STATE"])/"x.json"
            def broken(temporary):
                temporary.write_text("{");raise OSError("disk")
            with self.assertRaises(OSError):sidekick.replace_with(target,broken)
            self.assertEqual(list(target.parent.iterdir()),[])
        finally:
            subprocess.run(["rm","-rf",os.environ.pop("BROKER_SIDEKICK_STATE")])


if __name__=="__main__":unittest.main()
