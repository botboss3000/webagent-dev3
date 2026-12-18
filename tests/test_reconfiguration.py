import importlib.util,unittest
from pathlib import Path
path=Path(__file__).resolve().parents[1]/"build-service/reconfigure.py"
spec=importlib.util.spec_from_file_location("test_reconfigure",path);reconfigure=importlib.util.module_from_spec(spec);spec.loader.exec_module(reconfigure)
class Tests(unittest.TestCase):
 def test_port_replaces_only_api_without_compilation(self):
  old={"port":8081,"bind_address":"127.0.0.1","public_origin":"https://dev.example","checkout_root":"/source"}
  result=reconfigure.plan(old,{**old,"port":8083})
  self.assertEqual(result["services"],["api"]);self.assertFalse(result["compile_required"])
  self.assertEqual(reconfigure.plan(old,{**old,"public_origin":"https://other.example"})["services"],["api","loop"])
  self.assertEqual(reconfigure.plan(old,old)["services"],[])
 def test_storage_and_identity_changes_are_rejected_before_effects(self):
  old={"port":8081,"checkout_root":"/source"}
  with self.assertRaises(ValueError):reconfigure.plan(old,{**old,"checkout_root":"/elsewhere"})
 def test_unreconciled_receipt_blocks_a_new_operation(self):
  import tempfile,json
  with tempfile.TemporaryDirectory()as temporary:
   root=Path(temporary);path=root/"reconfiguration/receipt/receipt.json";path.parent.mkdir(parents=True)
   path.write_text(json.dumps({"status":"reconfiguring"}))
   with self.assertRaises(RuntimeError):reconfigure.ensure_reconciled(root)
   path.write_text(json.dumps({"status":"rolled_back"}));reconfigure.ensure_reconciled(root)
if __name__=="__main__":unittest.main()

class BootstrapMigrationTests(unittest.TestCase):
 def test_new_bridge_can_be_absent_only_from_previous_live_checkout(self):
  import tempfile
  from unittest.mock import patch
  path=Path(__file__).resolve().parents[1]/"build-service/install.py"
  spec=importlib.util.spec_from_file_location("migration_installer",path);installer=importlib.util.module_from_spec(spec);spec.loader.exec_module(installer)
  with tempfile.TemporaryDirectory()as temporary,patch.object(installer,"V3",Path(temporary)),patch.object(installer,"root_only",lambda:None):
   self.assertTrue(installer.snapshot_context(("v3/ability_plugin_worker.py",)))
   with self.assertRaises(FileNotFoundError):installer.snapshot_context(("v3/sandbox.py",))

class ListenerPreflightTests(unittest.TestCase):
 def test_active_listener_is_rejected(self):
  """A live listener must block replacement even when address reuse is enabled."""
  import socket
  with socket.socket()as listener:
   listener.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
   listener.bind(("127.0.0.1",0));listener.listen()
   with self.assertRaises(OSError):reconfigure.probe_listener(*listener.getsockname())
 def test_closed_listener_time_wait_does_not_block_return_to_original_port(self):
  """An accepted connection outlives a closed listener without reserving that service."""
  import socket
  with socket.socket()as listener:
   listener.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
   listener.bind(("127.0.0.1",0));address=listener.getsockname();listener.listen()
   with socket.create_connection(address,timeout=2)as client:
    accepted,_=listener.accept();accepted.close()
    self.assertEqual(client.recv(1),b"")
  reconfigure.probe_listener(*address)

class ResourceBudgetTests(unittest.TestCase):
 def test_api_thread_budget_replaces_only_api_with_retained_images(self):
  """Changing a bounded budget must not compile or replace unrelated services."""
  old={"port":8081,"bind_address":"127.0.0.1","public_origin":"https://dev.example","api_pids_limit":256}
  result=reconfigure.plan(old,{**old,"api_pids_limit":1024})
  self.assertEqual(result["services"],["api"])
  self.assertEqual(result["changed_fields"],["api_pids_limit"])
  self.assertFalse(result["compile_required"])

class StartupReadinessTests(unittest.TestCase):
 def setUp(self):
  path=Path(__file__).resolve().parents[1]/"build-service/install.py"
  spec=importlib.util.spec_from_file_location("readiness_installer",path);self.installer=importlib.util.module_from_spec(spec);spec.loader.exec_module(self.installer)
  self.config=self.installer._config_module
 def test_supervisor_waits_ninety_seconds_by_default_and_follows_the_scheduler_setting(self):
  """A slow-loading broker must not be killed after the old fixed 10 seconds."""
  self.assertEqual(self.config.scheduler_defaults()["startup_ready_seconds"],90)
  self.assertEqual(self.installer.startup_ready_seconds({"scheduler":self.config.scheduler_defaults()}),90)
  self.assertEqual(self.installer.startup_ready_seconds({"scheduler":{"startup_ready_seconds":240}}),240)
  self.assertEqual(self.installer.startup_ready_seconds({}),90)
  source=Path(self.installer.__file__).read_text()
  self.assertNotIn("raise RuntimeError(\"broker did not become ready\")",source)
  self.assertIn("did not become ready within \" + str(ready_seconds)",source)
 def test_startup_readiness_wait_is_bounded(self):
  for bad in (9,901,"90",90.5,True):
   with self.assertRaises(ValueError,msg=repr(bad)):self.config.validate({**self.config.defaults(),"scheduler":{"startup_ready_seconds":bad}})
