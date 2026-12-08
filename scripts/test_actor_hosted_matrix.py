"""The hosted ARM runner may provide exactly four cores for server and clients."""
import importlib.util
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[1] / "tests/fixtures/actor_http/hosted_matrix.py"
spec = importlib.util.spec_from_file_location("hosted_matrix", PATH)
matrix = importlib.util.module_from_spec(spec)
spec.loader.exec_module(matrix)


class CpuPlanTests(unittest.TestCase):
    def test_exactly_four_cores_share_only_the_fourth(self):
        servers, clients = matrix.cpu_plan({6: "6-7", 1: "0-1", 2: "2-3", 3: "2-3", 5: "4-5"}, 4)
        self.assertEqual(servers, [1, 2, 5, 6])
        self.assertEqual(clients, [6])

    def test_spare_cores_keep_clients_separate(self):
        self.assertEqual(matrix.cpu_plan({n: str(n) for n in range(6)}, 4), ([0, 1, 2, 3], [4, 5]))

    def test_automatic_matrix_keeps_supported_counts(self):
        self.assertEqual(matrix.cpu_plan({0: "0", 2: "2", 4: "4"}), ([0, 2], [4]))
        self.assertEqual(matrix.cpu_plan({6: "6-7", 7: "6-7"}), ([6], [6]))

    def test_quota_observes_tightest_ancestor(self):
        self.assertEqual(matrix.quota_cores({"/": "max 100000", "parent": "250000 100000", "child": "400000 100000"}), 2.5)
        self.assertIsNone(matrix.quota_cores({"/": "max 100000"}))
        self.assertIsNone(matrix.quota_cores({"unknown": "no visible v2 entry"}))

    def test_insufficient_cores_cannot_qualify_a_four_core_run(self):
        with self.assertRaisesRegex(ValueError, "only 2 available"):
            matrix.cpu_plan({0: "0-1", 1: "0-1", 2: "2-3", 3: "2-3"}, 4)
