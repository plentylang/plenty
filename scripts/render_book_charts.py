"""mdBook preprocessor for SVG files produced by executable Plenty examples."""

import base64
import html
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from xml.etree import ElementTree


# A preview belongs to the runnable fence and expected stdout immediately above it.
EXAMPLE = re.compile(
    r"(?P<listing>^```plenty\n(?P<code>(?:(?!^```).*\n)*)^```\n"
    r"^```output\n(?P<output>(?:(?!^```).*\n)*)^```\n\s*)"
    r"^\{\{#chart (?P<file>[\w-]+\.svg) (?P<alt>[^\n{}]+)\}\}$",
    re.MULTILINE,
)


def render(match, page):
    filename = match["file"]
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "chart.plenty").write_text(match["code"])
        try:
            stdout = subprocess.check_output(
                ["plenty", "--fast-compile", "chart.plenty"], cwd=root, text=True,
                env=dict(os.environ, RUST_LOG="warn"),
            )
            if stdout != match["output"]:
                raise ValueError(f"unexpected example output {stdout!r}")
            svg = (root / filename).read_bytes()
            if ElementTree.fromstring(svg).tag != "{http://www.w3.org/2000/svg}svg":
                raise ValueError("expected an SVG document")
        except (OSError, ValueError, ElementTree.ParseError, subprocess.CalledProcessError) as error:
            raise ValueError(f"{page} ({filename}): {error}") from error
    data = base64.b64encode(svg).decode("ascii")
    image = f'<img alt="{html.escape(match["alt"])}" src="data:image/svg+xml;base64,{data}">'
    return match["listing"] + image


def process(items):
    for item in items:
        chapter = item.get("Chapter")
        if chapter is None:
            continue
        page = chapter["path"]
        if "{{#chart " in chapter["content"]:
            content = EXAMPLE.sub(lambda match: render(match, page), chapter["content"])
            if "{{#chart " in content:
                raise ValueError(f"{page}: expected a chart directive after a Plenty example and its output")
            chapter["content"] = content
        process(chapter["sub_items"])


if __name__ == "__main__":
    if sys.argv[1:2] == ["supports"]:
        sys.exit(0 if sys.argv[2:] == ["html"] else 1)
    _, book = json.load(sys.stdin)
    process(book["items"])
    json.dump(book, sys.stdout)
