"""Start-up admission (#408, 12-23): the queue pass a restarted broker runs holds the broker lock like every other
caller (build-service/README.md, `queue_tick` in the agent guide), so admission cannot run twice at once right after
an install."""
import threading
import unittest
from unittest.mock import patch

import test_admin_build as fixtures
import test_waiting_reasons as reasons

host = fixtures.host


class StartupAdmissionTests(unittest.TestCase):
    queued = reasons.WaitingReasonTests.queued
    tearDown = reasons.WaitingReasonTests.tearDown

    def setUp(self):
        reasons.WaitingReasonTests.setUp(self)
        target = patch.dict(host.CONFIG["scheduler"], {"mode": "enforce"})  # the restarted broker enforces too
        target.start()
        self.addCleanup(target.stop)

    def restart(self):
        """Stop the broker and start a new one over the same job records, as after a broker install."""
        self.broker.shutdown()
        self.broker = host.Broker(self.state, self.runner)
        return self.broker

    def test_the_start_up_queue_pass_holds_the_broker_lock(self):
        seen = []
        with patch.object(host.Broker, "_start_next", lambda broker: seen.append(broker.lock.holder_ident == threading.get_ident())):
            self.restart()
        self.assertTrue(seen)
        self.assertTrue(all(seen))

    def test_a_queue_pass_from_another_thread_cannot_admit_the_start_up_job_again(self):
        # A job the start-up pass admits can end and run admission from its own thread while that pass is still
        # busy with the next job; a timer's queue_tick stands in for it here.
        job = self.queued({"v3/crates/a/src/lib.rs": "a1"})
        self.broker._save(job)
        runs, brokers, ticks = [], [], []
        real_start, real_candidate, main = host.Broker._start_next, host.release.candidate, threading.get_ident()
        def start_next(broker):
            brokers.append(broker)
            return real_start(broker)
        def slow_candidate(*args, **kwargs):
            if not ticks and threading.get_ident() == main:  # the start-up pass is between its read and its writes
                tick = threading.Thread(target=brokers[-1].queue_tick, name="tick")
                ticks.append(tick)
                tick.start()
                tick.join(1)
            return real_candidate(*args, **kwargs)
        with patch.object(host.Broker, "_start_next", start_next), \
                patch.object(host.release, "candidate", slow_candidate), \
                patch.object(host.Broker, "_run", lambda broker, job, *args, **kwargs: runs.append(job["job_id"])):
            restarted = self.restart()
            ticks[0].join(10)
            restarted.pool.shutdown(wait=True)
        self.assertEqual([job["job_id"]], runs)  # admitted once
        self.assertEqual({job["job_id"]}, restarted.active_jobs)


if __name__ == "__main__":
    unittest.main()
