"""Exercise the audit's checks with synthetic traces, without building Plenty."""
import unittest

from audit_std import BLOCKED, COUNTED, inventory, parse
from std_cases import Probe

OK = "ok True"
OOM = "error AllocError.OutOfMemory"
START = [*BLOCKED, "enabled True", "case sample ordinary", OK, *BLOCKED, OOM]
INDEPENDENT = [*BLOCKED, OK, *COUNTED, OK]
REFUSED = ["-2", OOM, "baseline", "48", "-2", "-1 1", OOM, "baseline"]
SUCCESS = ["48", "-1 1", "72", OK, "-1 2", "baseline"]


def read(*lines, paired=False):
    probe = Probe("sample", "call()", "True", "explicit()" if paired else "")
    return list(parse("test", [probe], "\n".join(lines).encode()))


class AllocationAudit(unittest.TestCase):
    def test_inventory(self):
        inventory()

    def test_routing_requires_both_observations(self):
        # The selected grants alone cannot identify a mixed result.
        output = read(*START, *INDEPENDENT, *REFUSED, *SUCCESS,
                      "case sample explicit", *BLOCKED, OOM, *REFUSED, *SUCCESS, paired=True)
        self.assertEqual(output, [
            ("test.sample", False, [("selected", [48, 72]), ("mixed", [48, 72])])
        ])
        self.assertEqual(read(*START, *BLOCKED, OOM, OK, "baseline")[0][2], [("system", [])])

    def test_equal_requests_have_distinct_releases(self):
        grants = [*START, *INDEPENDENT, *REFUSED, "48", "48", OK, "-1 2"]
        self.assertEqual(read(*grants, "-1 1", "baseline")[0][2], [("selected", [48, 48])])
        with self.assertRaisesRegex(SystemExit, "release of inactive grant 2"):
            read(*grants, "-1 2", "baseline")

    def test_incomplete_or_incorrect_trials_are_never_valid_measurements(self):
        for bad in [
            [*BLOCKED, "enabled False"],
            [*START, *BLOCKED, OK, *COUNTED, "ok False"],
            [*START, *INDEPENDENT, *SUCCESS],
            [*START, *INDEPENDENT, *REFUSED, "56", *SUCCESS[1:]],
            [*START, *INDEPENDENT, *REFUSED, *SUCCESS[:-2], "baseline"],
            [*START, *INDEPENDENT, *REFUSED, *SUCCESS, "-1 1"],
            [*START, *INDEPENDENT, *REFUSED, "48", "72", OK, "-1 2", "-1 2", "baseline"],
            [*START, *INDEPENDENT, *REFUSED, "48", "-1 2", "72", OK, "-1 1", "baseline"],
            [*START, *INDEPENDENT, "-2", OK, "baseline"],
            [*START, *INDEPENDENT, "-2", "error AllocError.CapacityOverflow", "baseline"],
            [*START, *INDEPENDENT, *REFUSED, *SUCCESS[:-1]],
        ]:
            with self.subTest(trace=bad), self.assertRaises(SystemExit):
                read(*bad)


if __name__ == "__main__":
    unittest.main()
