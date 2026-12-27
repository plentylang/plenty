"""Run the live page client's tree tests, which need only Node.js."""

import shutil
import subprocess
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


class WebappClientTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_tree_rules(self):
        run = subprocess.run(
            ["node", "--test", str(REPO / "tests/webapp/tree.test.js")],
            capture_output=True, text=True, timeout=120,
        )
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
