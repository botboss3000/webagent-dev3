"""The broker sleeps when idle (build-service/README.md "Sleep when idle"): when it may, how requests survive it, and the
supervisor's real loop with a stand-in broker process (sleep, wake, failed wake, timed wake, stop)."""
import asyncio, importlib.util, json, os, signal, socket, subprocess, sys, tempfile, textwrap, threading, time, types, unittest
from pathlib import Path
from unittest.mock import patch

from test_admin_build import FakeRunner, host

ROOT = Path(__file__).resolve().parents[1] / "build-service"
spec = importlib.util.spec_from_file_location("sleep_installer", ROOT / "install.py")
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)

HARNESS = textwrap.dedent('''
    import importlib.util, json, os, sys, argparse
    from pathlib import Path
    root, folder = Path(sys.argv[1]), Path(sys.argv[2])
    spec = importlib.util.spec_from_file_location("i", root / "install.py")
    i = importlib.util.module_from_spec(spec); spec.loader.exec_module(i)
    me = [sys.executable, __file__, str(root), str(folder)]
    i.RUNTIME = folder / "run"; i.SERVICE = root
    uid, gid = os.getuid(), os.getgid()
    i.CONFIG = {"app_uid": uid, "service_uid": uid, "service_gid": gid, "scheduler": {"startup_ready_seconds": 10}}
    i.directory = lambda p: os.open(p, os.O_RDONLY | os.O_DIRECTORY)
    i.protected_directory = lambda parent, name, mode, gid=None: os.open(name, os.O_RDONLY | os.O_DIRECTORY, dir_fd=parent)
    i.os.fchown = lambda *a: None
    i.PRIVILEGES = type("P", (), {"owner": staticmethod(lambda info: 0), "chown": staticmethod(lambda *a: None)})
    i.archive_rollbacks = lambda: {}
    real = i.read_regular
    i.read_regular = lambda d, name, *a, **k: b"def serve(*a): pass" if name == "resource_control.py" else real(d, name, *a, **k)
    i.snapshot_server = lambda *a: None
    def child(host_fd, listener_fd, sleep_fd):
        os.set_inheritable(listener_fd, True); os.set_inheritable(sleep_fd, True)
        os.execv(sys.executable, [sys.executable, str(folder / "broker.py"), str(listener_fd), str(sleep_fd), str(folder)])
    i._drop_and_exec = child
    def sleep(listener, attempt=1):
        os.set_inheritable(listener.fileno(), True)
        os.execv(sys.executable, me + [str(listener.fileno()), str(attempt)])
    i._sleep = sleep
    listener, attempt = None, 1
    if len(sys.argv) > 3:
        import socket
        listener, attempt = socket.socket(fileno=int(sys.argv[3])), int(sys.argv[4])
        os.set_inheritable(listener.fileno(), False)
        run = i.directory(i.RUNTIME)
        if i.wait_asleep(listener, run, float((folder / "minutes").read_text())) is None:
            sys.exit(0)
    service = i.directory(root)
    i._supervisor(service, os.open("/dev/null", os.O_WRONLY), listener, attempt)
''')
# Answers every line with its start number; "sleep" makes it sleep, "crash" ends it badly; starts listed in fail-starts fail.
BROKER = textwrap.dedent('''
    import os, socket, sys, time
    from pathlib import Path
    folder = Path(sys.argv[3]); log = folder / "starts"
    with log.open("a") as out: out.write("x")
    number = len(log.read_text())
    if str(number) in (folder / "fail-starts").read_text().split(): sys.exit(3)
    listener = socket.socket(fileno=int(sys.argv[1]))
    while True:
        conn, _ = listener.accept()
        try:
            conn.settimeout(0.05)
            try: line = conn.recv(100).decode().strip()
            except TimeoutError: line = ""
            if line == "sleep":
                os.write(int(sys.argv[2]), b"s")
                while not (folder / "run/asleep.json").exists(): time.sleep(0.01)
            conn.sendall((str(number) + "\\n").encode())
        except OSError: line = ""
        conn.close()
        if line == "sleep": sys.exit(75)
        if line == "crash": sys.exit(9)
''')


class SupervisorTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        (self.folder / "run").mkdir()
        for name, text in (("supervisor.py", HARNESS), ("broker.py", BROKER), ("fail-starts", ""), ("minutes", "60")):
            (self.folder / name).write_text(text)
        self.process = None

    def start(self):
        self.errors = (self.folder / "errors").open("w+")
        self.process = subprocess.Popen([sys.executable, str(self.folder / "supervisor.py"), str(ROOT), str(self.folder)],
                                        stdout=subprocess.DEVNULL, stderr=self.errors)
        self.addCleanup(self.errors.close)
        self.addCleanup(self.process.wait)
        self.addCleanup(self.process.terminate)  # its stand-in broker ends with it
        self.until(lambda: self.ready().get("ready"))

    def ready(self):
        try:
            return json.loads((self.folder / "run/ready.json").read_text())
        except FileNotFoundError:
            return {}

    def until(self, check, seconds=30):
        deadline = time.monotonic() + seconds
        while not check():
            self.errors.flush()
            self.assertLess(time.monotonic(), deadline, (self.folder / "errors").read_text())
            time.sleep(0.02)

    def ask(self, line):
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(30)
            client.connect(str(self.folder / "run/build.sock"))
            client.sendall(line.encode() + b"\n")
            return client.recv(100).decode().strip()

    def sleep(self):
        self.ask("sleep")
        self.assertTrue((self.folder / "run/asleep.json").exists())  # before the broker stopped answering
        self.until(lambda: self.ready().get("asleep"))

    def test_requests_during_the_sleep_wake_it_and_none_is_lost(self):
        self.start()
        pid = self.process.pid
        for round_number in range(2, 5):
            self.sleep()
            answers = []
            clients = [threading.Thread(target=lambda: answers.append(self.ask("hello"))) for _ in range(20)]
            for client in clients: client.start()
            for client in clients: client.join(30)
            self.assertEqual([str(round_number)] * 20, answers)
            self.until(lambda: not (self.folder / "run/asleep.json").exists())
            self.assertEqual("request", json.loads((self.folder / "run/last-wake.json").read_text())["cause"])
        self.assertIsNone(self.process.poll())
        self.assertEqual(pid, self.ready()["supervisor_pid"])

    def test_failed_wakes_are_tried_again_with_the_request_still_waiting(self):
        (self.folder / "fail-starts").write_text("2 3")
        self.start(); self.sleep()
        self.assertEqual("4", self.ask("hello"))
        self.until(lambda: not self.ready().get("asleep") and self.ready().get("ready"))
        record = json.loads((self.folder / "run/start-failures.json").read_text())
        self.assertEqual(2, record["recovered"][0]["count"])

    def test_a_broker_that_never_starts_ends_the_service_with_an_error(self):
        (self.folder / "fail-starts").write_text("2 3 4 5 6")
        self.start(); self.sleep()
        with self.assertRaises(OSError):
            if not self.ask("hello"): raise ConnectionError("closed without an answer")
        self.assertNotEqual(0, self.process.wait(30))
        self.assertEqual("xxxx", (self.folder / "starts").read_text())
        self.assertFalse((self.folder / "run/asleep.json").exists())

    def test_it_wakes_by_itself_after_the_longest_sleep(self):
        (self.folder / "minutes").write_text("0.01")
        self.start(); self.ask("sleep")
        self.until(lambda: (self.folder / "starts").read_text() == "xx")
        self.assertEqual("timer", json.loads((self.folder / "run/last-wake.json").read_text())["cause"])

    def test_a_stop_while_asleep_ends_cleanly(self):
        self.start(); self.sleep()
        self.until(lambda: Path("/proc/%d/cmdline" % self.process.pid).read_bytes().count(b"\0") > 4)
        time.sleep(1)
        self.process.send_signal(signal.SIGTERM)
        self.assertEqual(0, self.process.wait(15))
        self.assertFalse((self.folder / "run/asleep.json").exists())
        self.assertFalse(self.ready()["ready"])

    def test_a_crash_ends_the_service_with_an_error_so_systemd_starts_it_again(self):
        self.start(); self.ask("crash")
        self.assertNotEqual(0, self.process.wait(20))


class ServeTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        self.path = str(Path(temp.name) / "build.sock")
        self.listener = socket.socket(socket.AF_UNIX); self.listener.bind(self.path); self.listener.listen(16)
        self.addCleanup(self.listener.close)
        self.marks, self.asked, self.may, self.seconds = [], [], True, 0
        test = self
        class Stand:
            runner = types.SimpleNamespace(secrets=())
            def asked(self, label): test.asked.append(label)
            def may_sleep(self): return test.may
            def handle(self, request): time.sleep(test.seconds); return "done"
        self.quiet = asyncio.Event()
        for change in (patch.object(host, "SLEEP_SETTLE_SECONDS", 0.05),
                       patch.dict(host.CONFIG, {"service_uid": os.getuid(), "app_uid": os.getuid()})):
            change.start(); self.addCleanup(change.stop)
        self.service = asyncio.create_task(host.serve(Stand(), self.listener, self.quiet, lambda on: self.marks.append(on) or True))
        await asyncio.sleep(0.05)

    async def ask(self):
        reader, writer = await asyncio.open_unix_connection(self.path)
        writer.write(json.dumps({"id": "1", "name": "v3_build_status", "arguments": {}}).encode() + b"\n")
        reply = json.loads(await reader.readline())
        writer.close()
        return reply["status"]

    async def test_it_ends_with_the_socket_still_open_for_the_next_broker(self):
        self.assertEqual("success", await self.ask())
        self.assertEqual(["v3_build_status"], self.asked)
        self.quiet.set()
        await asyncio.wait_for(self.service, 5)
        self.assertEqual([True], self.marks)
        client = socket.socket(socket.AF_UNIX); self.addCleanup(client.close)
        client.connect(self.path)  # kept in the supervisor's listener
        self.listener.settimeout(1)
        self.listener.accept()[0].close()

    async def test_an_open_request_is_answered_first(self):
        self.seconds = 0.5
        asking = asyncio.create_task(self.ask())
        await asyncio.sleep(0.1)
        self.quiet.set()
        await asyncio.wait_for(self.service, 5)
        self.assertEqual("success", await asyncio.wait_for(asking, 1))

    async def test_a_stop_lets_an_open_request_get_its_answer(self):
        self.seconds = 0.5
        asking = asyncio.create_task(self.ask())
        await asyncio.sleep(0.1)
        self.service.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await asyncio.wait_for(self.service, 5)
        self.assertEqual("success", await asyncio.wait_for(asking, 1))

    async def test_a_sleep_called_off_goes_on_answering(self):
        self.may = False
        self.quiet.set()
        await asyncio.sleep(0.4)
        self.assertEqual([True, False], self.marks)
        self.assertEqual("success", await self.ask())
        self.service.cancel()


class MaySleepTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        change = patch.dict(host.CONFIG, {"runtime_root": temp.name}); change.start(); self.addCleanup(change.stop)
        self.broker = host.Broker(Path(temp.name) / "jobs", FakeRunner())
        self.now = time.time()
        self.broker._asked = (self.now - 3600, "v3_build_work.status")

    def why(self, minutes=15):
        return self.broker.sleep_blocker(minutes, self.now)

    def test_an_idle_broker_may_sleep_and_the_apps_own_reads_do_not_keep_it_awake(self):
        self.assertIsNone(self.why())
        self.broker.asked("v3_build_audit.pending"); self.broker.asked("v3_build_dashboard")
        self.assertIsNone(self.why())
        self.broker.asked("v3_build_work.begin")
        self.assertEqual("asked: v3_build_work.begin", self.why())

    def test_work_keeps_it_awake(self):
        for status in ("queued", "running", "parked", "needs_decision"):
            self.broker.jobs["j"] = {"job_id": "j", "status": status}
            self.assertEqual("a job is open", self.why(), status)
        self.broker.jobs.clear()
        self.broker.work["k"] = {"key": "k", "task_id": "t", "status": "open", "then_release": {"state": "waiting"}}
        self.assertEqual("a release order", self.why())
        self.broker.work.clear()
        with patch.object(self.broker, "_maintenance", return_value={"drained": True}):
            self.assertEqual("a broker install", self.why())
        with patch.object(self.broker.audit, "running_launches", return_value=[{"id": "a"}]):
            self.assertEqual("an auditor or Steward chat", self.why())
        self.assertIsNone(self.why())

    def test_a_task_counts_until_its_owner_is_gone(self):
        clock = self.broker.scheduler.store.clock()
        rows = {"t": {"state": "owned", "heartbeat": clock - 60}}
        with patch.object(self.broker.scheduler, "tasks_snapshot", return_value=rows):
            self.assertEqual("a task is kept alive", self.why())
            rows["t"]["heartbeat"] = clock - 1801
            self.assertIsNone(self.why())

    def test_off_by_default_but_measured(self):
        settings = {"idle_sleep_minutes": 0}
        with patch.object(self.broker, "_merge_settings", side_effect=lambda: settings):
            self.assertFalse(self.broker.sleep_tick(self.now)); self.assertFalse(self.broker.may_sleep())
            settings["idle_sleep_minutes"] = 15
            self.assertTrue(self.broker.sleep_tick(self.now)); self.assertTrue(self.broker.may_sleep())
        tally = json.loads((self.broker.work_dir / "idle-sleep.json").read_text())
        self.assertEqual({"could sleep": 2}, tally["minutes"])

    def test_after_a_wake_by_the_clock_it_sleeps_again_soon(self):
        marker = Path(host.CONFIG["runtime_root"]) / "last-wake.json"
        with patch.object(self.broker, "_merge_settings", return_value={"idle_sleep_minutes": 15}):
            marker.write_text(json.dumps({"cause": "timer", "at": self.now})); self.broker.woken(self.now)
            self.assertIsNone(self.broker.sleep_blocker(15, self.now + 181))
            marker.write_text(json.dumps({"cause": "request", "at": self.now})); self.broker.woken(self.now)
            self.assertEqual("asked: start", self.broker.sleep_blocker(15, self.now + 181))

    def test_the_settings_are_bounded_and_read_live(self):
        config = host._config_module
        self.assertEqual((0, 60), config.idle_sleep(config.scheduler_defaults()))
        self.assertLessEqual({"idle_sleep_minutes", "idle_wake_minutes"}, config.LIVE_KEYS)
        for bad in ({"idle_sleep_minutes": 4}, {"idle_sleep_minutes": True}, {"idle_wake_minutes": 5}):
            with self.assertRaisesRegex(ValueError, "idle_sleep_minutes"):
                config.validate({**config.defaults(), "scheduler": bad})
        self.assertEqual(installer.SLEEP_EXIT, host.SLEEP_EXIT)


if __name__ == "__main__":
    unittest.main()
