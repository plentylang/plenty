"""Regression gates for the mixed event/worker qualification harness."""
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests/fixtures/actor_http"))
import mixed_blocking as mixed


class MixedBlockingTests(unittest.TestCase):
    def test_worker_reply_checks_data_and_clock_order(self):
        def reply(data, worker, actor):
            return 200, data + struct.pack("<QQ", worker, actor)

        self.assertEqual(mixed.verify_worker(reply(mixed.PAYLOAD, 100, 130), "file"), 30)
        self.assertEqual(mixed.verify_worker(reply(mixed.FETCH_BODY, 100, 130), "fetch"), 30)
        with self.assertRaisesRegex(RuntimeError, "fetch reply"):
            mixed.verify_worker(reply(mixed.PAYLOAD, 100, 130), "fetch")
        with self.assertRaisesRegex(RuntimeError, "file reply"):
            mixed.verify_worker(reply(b"wrong file", 100, 130), "file")
        with self.assertRaisesRegex(RuntimeError, "ticks"):
            mixed.verify_worker(reply(mixed.PAYLOAD, 130, 100), "file")

    def test_window_rejects_stalled_client_and_slow_completion(self):
        histograms = {name: mixed.LatencyHistogram() for name in mixed.P99_MS}
        worst = dict.fromkeys(histograms, 0)
        for hist in histograms.values():
            hist.add(2_000_000)
        mixed.check_window(histograms, [1] * 6, worst)
        self.assertGreaterEqual(worst["delivery"], 2)
        with self.assertRaisesRegex(RuntimeError, "client stalled"):
            mixed.check_window(histograms, [1, 1, 1, 0, 1, 1], worst)
        histograms["delivery"].add(60_000_000)
        with self.assertRaisesRegex(RuntimeError, "delivery p99"):
            mixed.check_window(histograms, [1] * 6, worst)
