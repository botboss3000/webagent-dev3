"""RELEASE CRITICAL PATH (12-20): work that does not feed the next step runs beside it.
Item 4: the browser follower image builds in the background after the api and loop images, and the release joins it
before deployment (it was 52-65 s on the critical path of releases 7d7b1e05 and 38e8ca73)."""
import threading,types,unittest
from pathlib import Path
from unittest.mock import Mock,patch
import test_admin_build as fixtures

host=fixtures.host


def background(work,name="background"):
    """executor.background's contract: start now, result() joins and re-raises."""
    outcome={}
    def run():
        try:outcome["value"]=work()
        except BaseException as error:outcome["error"]=error
    thread=threading.Thread(target=run,daemon=True);thread.start()
    def result():
        thread.join(10)
        if "error"in outcome:raise outcome["error"]
        return outcome.get("value")
    return types.SimpleNamespace(result=result)


class BrowserImageBesideTests(unittest.TestCase):
    def runner(self):
        job={"job_id":"j1","images":{}}
        runner=types.SimpleNamespace(resources=types.SimpleNamespace(enabled=True),job_context=types.SimpleNamespace(job=job),secrets=[],
            executor=types.SimpleNamespace(background=background,preflight_packaging=lambda job,blob:{},
                engine=lambda *a,**k:(Path("/artifacts"),types.SimpleNamespace(result=lambda:"tests passed\n"))),
            resource_progress=lambda job:None,retain_image=lambda image,job_id:None,
            _package_roles=lambda job,blob,artifacts,roles:{role:("sha256:"+"1"*64,role+" log\n","c"*64)for role in roles})
        go=threading.Event();runner.browser_started=threading.Event()
        def browser(job,blob,artifacts):
            runner.browser_started.set()
            if not go.wait(5):raise RuntimeError("never released")
            job.setdefault("follower_images",{})["browser"]="sha256:"+"2"*64
        runner._package_browser=browser
        for name in("browser_pending","join_browser"):setattr(runner,name,getattr(host.Runner,name).__get__(runner))
        return runner,job,go
    def test_the_api_build_returns_while_the_browser_image_still_builds(self):
        runner,job,go=self.runner()
        with patch.object(host.image_reuse_module,"recipe_receipt",return_value={}),patch.object(host.image_reuse_module,"digest",return_value="d"),\
             patch.object(host.image_reuse_module,"source_receipt",return_value="r"),patch.object(host.image_reuse_module,"record",return_value={}):
            image,log=host.Runner.build(runner,b"blob","j1","api")
        self.assertEqual(image,"sha256:"+"1"*64);self.assertTrue(runner.browser_started.wait(5))
        self.assertNotIn("follower_images",job);self.assertIn("j1",runner.browser_pending())
        # The release joins it before deployment.
        go.set();runner.join_browser(job)
        self.assertEqual(job["follower_images"]["browser"],"sha256:"+"2"*64);self.assertNotIn("j1",runner.browser_pending())
    def test_a_join_records_an_unexpected_error_and_never_raises(self):
        runner,job,go=self.runner()
        runner.browser_pending()["j1"]=background(lambda:(_ for _ in ()).throw(RuntimeError("buildkit gone")))
        runner.join_browser(job)
        self.assertIn("buildkit gone",job["follower_images_error"])
        runner.join_browser(job)  # nothing pending: no-op
    def test_the_release_joins_the_browser_image_with_its_other_early_work(self):
        joined=[];broker=types.SimpleNamespace(runner=types.SimpleNamespace(join_browser=joined.append,secrets=[]),lock=threading.Lock())
        job={"job_id":"j1"};host.Broker._join_early(broker,job,{})
        self.assertEqual(joined,[job])
    def test_image_builds_take_the_packaging_lock(self):
        runner=types.SimpleNamespace();lock=host.Runner.packaging_lock(runner)
        self.assertIs(lock,host.Runner.packaging_lock(runner))
        source=Path(host.__file__).read_text()
        self.assertIn("with self.packaging_lock(),self.executor.packager(",source)


if __name__=="__main__":unittest.main()
