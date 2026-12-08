"""Latency summaries for long actor workloads use bounded storage."""

import importlib.util
from pathlib import Path
import unittest


path = Path(__file__).resolve().parents[1] / "tests/fixtures/actor_http/resource_pressure.py"
spec = importlib.util.spec_from_file_location("actor_pressure_fixture", path)
pressure = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pressure)


class HistogramTests(unittest.TestCase):
    def test_quantiles_report_the_upper_edge_of_the_nearest_rank_bucket(self):
        histogram = pressure.LatencyHistogram()
        self.assertEqual(histogram.summary(), {"count": 0})
        for ns in [10] * 49 + [128] * 49 + [4096] * 2:
            histogram.add(ns)
        self.assertEqual(histogram.summary(), {
            "count": 100, "p50_ms": 131 / 1e6, "p99_ms": 4223 / 1e6,
        })

    def test_every_integer_bit_width_uses_bounded_buckets(self):
        histogram = pressure.LatencyHistogram()
        for shift in range(58):
            for high in range(64):
                ns = high << shift
                histogram.add(ns)
                histogram.add(ns + (1 << shift) - 1)
        self.assertLess(len(histogram.buckets), 2048)
        self.assertEqual(max(histogram.buckets), (1 << 63) - 1)
