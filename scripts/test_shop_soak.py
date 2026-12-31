"""Tests the rules by which examples/shop_server/soak.py judges a run."""

import importlib.util
from pathlib import Path
import random
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("shop_soak", ROOT / "examples/shop_server/soak.py")
soak = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = soak
SPEC.loader.exec_module(soak)

MEBIBYTE = soak.MEBIBYTE


class Books(unittest.TestCase):
    def problems(self, tally, stocked, amount, sold):
        found, _ = soak.reconcile(
            {"tea": stocked}, {"tea": soak.Tally(*tally)}, {"tea": amount}, {"tea": sold}
        )
        return " ".join(found)

    def test_agreement(self):
        self.assertEqual(self.problems((3, 0, 0), 5, 2, 3), "")
        self.assertEqual(self.problems((5, 2, 0), 5, 0, 5), "")

    def test_an_item_that_nobody_wanted(self):
        self.assertEqual(soak.reconcile({"tea": 5}, {}, {"tea": 5}, {}), ([], 0))

    def test_lost_sale(self):
        self.assertIn("lost sale", self.problems((3, 0, 0), 5, 3, 2))
        # An unknown result does not hide the loss of a confirmed one.
        self.assertIn("lost sale", self.problems((3, 0, 4), 5, 3, 2))

    def test_repeated_sale(self):
        self.assertIn("repeated sale", self.problems((3, 0, 0), 5, 1, 4))
        self.assertIn("repeated sale", self.problems((1, 0, 1), 5, 2, 3))

    def test_unknown_sales_may_have_either_result(self):
        for sold in (1, 2, 3):
            found = soak.reconcile(
                {"tea": 5}, {"tea": soak.Tally(1, 0, 2)}, {"tea": 5 - sold}, {"tea": sold}
            )
            self.assertEqual(found, ([], sold - 1))

    def test_half_a_sale(self):
        self.assertIn("amount went", self.problems((3, 0, 0), 5, 3, 3))
        self.assertIn("amount went", self.problems((3, 0, 0), 2, -1, 3))

    def test_refused_with_some_left(self):
        self.assertIn("refused", self.problems((3, 1, 0), 5, 2, 3))

    def test_unexpected_and_missing_items(self):
        self.assertIn("not in stock", soak.reconcile({}, {}, {}, {"tea": 1})[0][0])
        self.assertIn("not in stock", soak.reconcile({"tea": 5}, {}, {}, {})[0][0])


class Failures(unittest.TestCase):
    def judge(self, started, ended, may_fail=True):
        cycle = soak.Cycle(0, may_fail=may_fail, begun=100, ended=110)
        cycle.failed(started, ended, "GET 500")
        return cycle.judge_failures(), len(cycle.problems)

    def test_during_the_fault(self):
        self.assertEqual(self.judge(104, 105), (0, 0))
        self.assertEqual(self.judge(99, 101), (0, 0))

    def test_the_last_failure_gives_the_time_to_recover(self):
        self.assertEqual(self.judge(112, 113), (2, 0))

    def test_outside_the_fault(self):
        self.assertEqual(self.judge(98, 99)[1], 1)
        self.assertEqual(self.judge(110 + soak.RECOVERY_SECONDS, 116)[1], 1)

    def test_a_fault_that_must_not_disturb_anyone(self):
        self.assertEqual(self.judge(104, 105, may_fail=False)[1], 1)

    def test_a_cycle_without_a_fault(self):
        cycle = soak.Cycle(0)
        cycle.failed(1, 2, "GET 500")
        cycle.judge_failures()
        self.assertIn("with no fault", cycle.problems[0])


class Memory(unittest.TestCase):
    """Runs of 900 cycles, about six hours, unless a test says otherwise."""

    def problems(self, values):
        return soak.judge_memory([round(value) for value in values], 15_000 * len(values))[1]

    def noise(self, seed, size=MEBIBYTE / 4):
        rng = random.Random(seed)
        return [2 * MEBIBYTE + rng.uniform(0, size) for _ in range(900)]

    def test_no_values_and_few_values(self):
        self.assertEqual(self.problems([]), [])
        self.assertEqual(self.problems([MEBIBYTE, 2 * MEBIBYTE, 3 * MEBIBYTE]), [])

    def test_noise_is_not_growth(self):
        for seed in range(20):
            self.assertEqual(self.problems(self.noise(seed)), [])
            self.assertEqual(self.problems(self.noise(seed, 4 * MEBIBYTE)), [])

    def test_steps_to_a_plateau_are_not_growth(self):
        steps = [2 * MEBIBYTE] * 50 + [4 * MEBIBYTE] * 150 + [5 * MEBIBYTE] * 700
        self.assertEqual(self.problems(steps), [])
        late = [2 * MEBIBYTE] * 800 + [4 * MEBIBYTE] * 100
        self.assertEqual(self.problems(late), [])

    def test_a_slow_leak(self):
        for seed in range(20):
            leak = [value + cycle * 3000 for cycle, value in enumerate(self.noise(seed))]
            self.assertIn("keeps growing", self.problems(leak)[0])

    def test_a_leak_in_one_fault_of_seven(self):
        leak = [value + cycle // 7 * 21_000 for cycle, value in enumerate(self.noise(1))]
        self.assertIn("keeps growing", self.problems(leak)[0])

    def test_a_leak_in_a_short_run(self):
        leak = [2 * MEBIBYTE + cycle * 200_000 for cycle in range(25)]
        self.assertIn("keeps growing", " ".join(self.problems(leak)))

    def test_a_jump_beyond_the_band(self):
        self.assertIn("went from", self.problems([2 * MEBIBYTE] * 5 + [11 * MEBIBYTE])[0])


class Repeatable(unittest.TestCase):
    def test_a_seed_gives_the_same_faults(self):
        first, second = (soak.Faults(None, 7) for _ in range(2))
        faults = [first.next() for _ in range(28)]
        self.assertEqual(faults, [second.next() for _ in range(28)])
        for start in range(0, 28, 7):
            names = [name for name, _ in faults[start : start + 7]]
            self.assertEqual(sorted(names), sorted(soak.Faults.names))


if __name__ == "__main__":
    unittest.main()
