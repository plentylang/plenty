import base64
import unittest
from unittest.mock import patch

from render_book_charts import process


class BookCharts(unittest.TestCase):
    def test_preview_comes_from_the_adjacent_listing(self):
        svg = b'<svg xmlns="http://www.w3.org/2000/svg"><title>Fresh</title></svg>'
        chapter = dict(path="plot.md", sub_items=[], content=(
            "```plenty\nother example\n```\n```output\nother output\n```\n\n"
            "```plenty\nsave chart\n```\n```output\n[]\n```\n\n{{#chart figure.svg A & B}}"
        ))

        def run(args, *, cwd, **kwargs):
            self.assertEqual((cwd / args[-1]).read_text(), "save chart\n")
            (cwd / "figure.svg").write_bytes(svg)
            return "[]\n"

        with patch("render_book_charts.subprocess.check_output", side_effect=run) as runner:
            process([{"Chapter": chapter}])
        runner.assert_called_once()
        self.assertIn(base64.b64encode(svg).decode(), chapter["content"])
        self.assertIn('alt="A &amp; B"', chapter["content"])

    def test_orphan_preview_fails_the_build(self):
        with self.assertRaisesRegex(ValueError, "plot.md"):
            process([{"Chapter": dict(path="plot.md", sub_items=[],
                                      content="{{#chart figure.svg An orphan}}")}])
