"""#402: the broker accepts every call the Builds page's controls make. The calls come from the contract file the app's
own test builds them against (crates/modules/administration/src/builds_page_calls.json), so a field the app adds or the
broker stops accepting fails here instead of on the page (the page's Suspend and Abandon were refused from 12-13 to 12-22
because the app sent request_id)."""
import json
import re
import unittest
from pathlib import Path
import test_admin_build as fixtures
host = fixtures.host

CONTRACT = Path(__file__).resolve().parents[1] / "crates/modules/administration/src/builds_page_calls.json"
# Refusals about the shape of the arguments; a refusal about state (job not parked, notice changed, archive missing)
# means the broker accepted the shape.
SHAPE = re.compile(r"(?i)unsupported|requires a valid|request_id required|takes job_id|requires job_id|action is queue_move"
                   r"|takes task_id|takes only|identity required|takes one")


class BuildsPageContractTests(unittest.TestCase):
    tearDown = fixtures.BuildTests.tearDown

    def setUp(self):
        fixtures.BuildTests.setUp(self)
        self.admin = dict(self.trusted, administrator=True, session_id=host.ADMIN_WORKSPACE)
        self.contract = json.loads(CONTRACT.read_text())["calls"]

    def send(self, call):
        return self.broker.handle({"id": "contract", "name": call["tool"], "arguments": call["arguments"],
                                   "timeout_seconds": 60, "trusted": self.admin, "workspace": host.ADMIN_WORKSPACE})

    def test_every_page_call_passes_the_broker_argument_check(self):
        refused = []
        for index, call in enumerate(self.contract):
            # Each call gets its own fresh task, so abandon and suspend act on a real open task.
            label = "page-contract-%02d" % index
            fixtures.BuildTests.call(self, "v3_build_work", {"action": "begin", "task_id": label,
                                                              "summary": "contract", "mode": "isolated"})
            key = next(k for k, i in self.broker.work.items() if i["task_id"] == label)
            call = json.loads(json.dumps(call).replace("a" * 64, key).replace("page-contract-task", label))
            try:
                answer = self.send(call)
                text = json.dumps(answer)
            except Exception as error:  # noqa: BLE001 - classified below
                text = type(error).__name__ + ": " + str(error)
            if SHAPE.search(text):
                refused.append(call["control"] + " -> " + text[:200])
        self.assertEqual(refused, [], "\n".join(refused))
        self.assertGreaterEqual(len(self.contract), 28)

    def test_page_abandon_twice_acts_once(self):
        [call] = [c for c in self.contract if c["control"].startswith("Abandon")]
        fixtures.BuildTests.call(self, "v3_build_work", {"action": "begin", "task_id": "page-contract-task",
                                                          "summary": "contract", "mode": "isolated"})
        key = next(k for k, i in self.broker.work.items() if i["task_id"] == "page-contract-task")
        call = json.loads(json.dumps(call).replace("a" * 64, key))
        first, again = self.send(call), self.send(call)
        self.assertEqual((first["status"], again["status"], again.get("repeated")), ("abandoned", "abandoned", True))


if __name__ == "__main__":
    unittest.main()
