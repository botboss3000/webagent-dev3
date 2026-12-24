"""12-21: an install found no gap while checks started non-stop (page-tests-faster waited 27 min), and a page release
queued during group C's install published before group C's own release, which then failed. Now a pending install holds
new starts, and while a broker install is live and uncommitted other tasks' releases wait for its release."""
import json,tempfile,threading,time,types,unittest
from pathlib import Path
from unittest.mock import patch
import test_admin_build as fixtures

host=fixtures.host


def broker(state=None,jobs=None,owners=()):
    folder=Path(tempfile.mkdtemp())
    fake=types.SimpleNamespace(_stopped_check_held=lambda job:None,maintenance_file=folder/"maintenance.json",jobs=jobs or {},work={})
    if state is not None:fake.maintenance_file.write_text(json.dumps(state))
    fake._maintenance=lambda:host.Broker._maintenance(fake)
    fake._install_hold=lambda:host.Broker._install_hold(fake)
    fake._install_owner_times=lambda:owners
    fake.wakes=[];fake._wake_queue_at=fake.wakes.append
    return fake


class InstallHoldTests(unittest.TestCase):
    def test_a_hold_names_its_task_and_lapses(self):
        self.assertIsNone(host.Broker._install_hold(broker()))
        self.assertEqual(host.Broker._install_hold(broker({"drained":False,"held":True,"task_id":"group-c-install","since":time.time()})),"group-c-install")
        self.assertIsNone(host.Broker._install_hold(broker({"drained":False,"held":True,"task_id":"x","since":time.time()-3600})))
        self.assertIsNone(host.Broker._install_hold(broker({"drained":True,"held":True,"task_id":"x","since":time.time()})))  # a drain rules instead
    def test_an_install_drain_holds_other_tasks_new_checks_until_it_ends(self):
        """12-22: checks started during an install's drain kept pushing the install back."""
        check=lambda task:host.Broker._check_held(fake,{"job_id":"c","task_id":task,"operation":"check"})
        fake=broker({"drained":True,"task_id":"installing","since":time.time()})
        self.assertIn("held by the broker install of task installing",check("other-task"))
        self.assertIsNone(check("installing"))  # the installing task's own checks still run
        # An operator's drain naming no task holds no checks, as before.
        fake=broker({"drained":True,"task_id":None})
        self.assertIsNone(check("other-task"))
        # Every install end (success, failure, timeout) resumes: the held check may start then.
        fake=broker({"drained":False,"task_id":None})
        self.assertIsNone(check("other-task"))
        # The pending hold before the drain still holds them.
        fake=broker({"drained":False,"held":True,"task_id":"installing","since":time.time()})
        self.assertIn("broker install pending",check("other-task"))
    def test_a_held_install_holds_other_releases_but_not_its_own(self):
        fake=broker({"drained":False,"held":True,"task_id":"owner-task","since":time.time()})
        self.assertIn("broker install pending",host.Broker._release_held(fake,{"job_id":"j","task_id":"other-task"}))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"j","task_id":"owner-task"}))
    def test_a_live_uncommitted_install_releases_first(self):
        now=time.time()
        # Within the grace after the install: other releases wait for its owner to finish.
        fake=broker(owners=(("owner-task",now-60),))
        self.assertIn("owner-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task","operation":"ui_deploy"}))
        self.assertEqual(fake.wakes,[now-60+300])  # the grace ends by the clock: the queue looks again then (12-21)
        # Past the grace with no release of the owner queued: others run (the unreleased limit still reverts it later).
        fake=broker(owners=(("owner-task",now-3600),))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        # The owner's release (any kind, plugin_deploy too) queued or running: others wait for it.
        fake=broker(jobs={"r":{"task_id":"owner-task","operation":"plugin_deploy","status":"queued"}},owners=(("owner-task",now-3600),))
        self.assertIn("owner-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        self.assertIsNone(host.Broker._release_held(fake,{"job_id":"r","task_id":"owner-task"}))
    def test_stacked_install_owners_release_oldest_first_and_never_wait_for_each_other(self):
        """12-23: two installs, both releases queued: each waited for the other and the whole queue stopped."""
        now=time.time()
        jobs={k:{"job_id":k,"task_id":k+"-task","operation":"host_service_deploy","status":"queued"}for k in("old","new")}
        fake=broker(jobs=jobs,owners=(("old-task",now-900),("new-task",now-60)))
        self.assertIsNone(host.Broker._release_held(fake,jobs["old"]))
        self.assertIn("old-task",host.Broker._release_held(fake,jobs["new"]))
        self.assertIn("old-task",host.Broker._release_held(fake,{"job_id":"j","task_id":"page-task"}))
        del jobs["old"]
        self.assertIsNone(host.Broker._release_held(fake,jobs["new"]))
    def test_the_install_owners_release_of_any_kind_goes_first(self):
        first={"owner-task"}
        older={"operation":"ui_deploy","task_id":"page-task","created_at":1}
        owner={"operation":"plugin_deploy","task_id":"owner-task","created_at":2}
        self.assertLess(host.Broker._start_order(owner,first),host.Broker._start_order(older,first))


class MaintenanceHoldTests(unittest.TestCase):
    def test_hold_and_resume_through_the_broker(self):
        fixture=fixtures.BuildTests("test_dashboard_is_admin_scoped_and_reports_confirmed_milestones");fixture.setUp()
        operator={**fixture.trusted,"local_caller":True}
        held=fixture.call("build_service_maintenance",{"action":"hold","task_id":"owner-task"},trusted=operator)
        self.assertEqual((held["drained"],held.get("held"),held["task_id"]),(False,True,"owner-task"))
        self.assertEqual(fixture.broker._install_hold(),"owner-task")
        resumed=fixture.call("build_service_maintenance",{"action":"resume","task_id":"owner-task"},trusted=operator)
        self.assertFalse(resumed.get("held"));self.assertIsNone(fixture.broker._install_hold())


if __name__=="__main__":unittest.main()
