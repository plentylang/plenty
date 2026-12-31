#!/usr/bin/env python3
"""Build an mdBook with visible, source-derived version metadata on every page."""

import argparse
import html
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib


def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args], text=True).strip()


def development_metadata(repo):
    version = tomllib.loads((repo / "Cargo.toml").read_text())["package"]["version"]
    revision = git(repo, "rev-parse", "HEAD")
    dirty = bool(git(repo, "status", "--porcelain", "--untracked-files=normal"))
    label = f"Development · {revision[:12]}" + (" · local changes" if dirty else "")
    return dict(label=label, revision=revision, package_version=version,
                channel="development", dirty=dirty)


def decorate(output, metadata, redirects=()):
    """Keep the version in the sidebar, with a separate label for printed copies."""
    label = html.escape(metadata["label"])
    sidebar = ('<aside class="docs-version" aria-label="Documentation version">'
               f'{label}</aside>')
    # mdBook uses an iframe instead of the chapter scrollbox without JavaScript.
    style = """<style id="docs-version-style">
@media screen {
    #mdbook-sidebar { display: flex; flex-direction: column; }
    .sidebar .sidebar-scrollbox, .sidebar .sidebar-iframe-outer {
        position: static;
        flex: 1;
        min-height: 0;
        width: auto;
    }
    html:not(.js) .sidebar-scrollbox { display: none; }
    html:not(.js) .sidebar noscript { display: contents; }
    .docs-version {
        padding: .8em 1em;
        border-top: 1px solid var(--sidebar-spacer);
        font-size: .9em;
        line-height: 1.5;
        overflow-wrap: anywhere;
        max-height: 45%;
        overflow-y: auto;
    }
    .docs-links {
        display: flex;
        align-items: baseline;
        justify-content: space-between;
        flex-wrap: wrap;
        column-gap: .5em;
        margin-top: .3em;
    }
    .docs-version a, .docs-version summary { color: var(--links); }
    .docs-version summary { cursor: pointer; }
    .docs-version ul { margin: .4em 0 0; padding: 0; list-style: none; }
    .docs-version [aria-current] { color: var(--sidebar-active); }
    .docs-print-version { display: none; }
}
</style>"""
    for page in output.rglob("*.html"):
        if page == output / "toc.html":
            continue  # mdBook's sidebar fragment, not a standalone page.
        if page.relative_to(output).as_posix() in redirects:
            continue  # Configured redirects have no content to label.
        content = page.read_text(encoding="utf-8")
        before, nav, rest = content.partition('<nav id="mdbook-sidebar"')
        if (not nav or "</head>" not in before or "</nav>" not in rest
                or "<main>" not in rest or "</main>" not in rest):
            raise ValueError(f"Unsupported mdBook page layout: {page}")
        content = before.replace("</head>", style + "\n</head>", 1)
        content += nav + rest.replace("</nav>", sidebar + "</nav>", 1)
        content = content.replace("</main>", f'<small class="docs-print-version">{label}</small></main>', 1)
        page.write_text(content, encoding="utf-8")
    (output / "docs-version.json").write_text(json.dumps(metadata, indent=2) + "\n")


def build_book(source, output, prefix, metadata):
    env = dict(os.environ, MDBOOK_OUTPUT__HTML__SITE_URL=prefix)
    result = subprocess.run(["mdbook", "build", str(source / "book"), "--dest-dir", str(output)],
                            env=dict(env, RUST_LOG="info"), check=True,
                            text=True, capture_output=True)
    print(result.stdout, end="")
    print(result.stderr, end="", file=sys.stderr)
    # mdBook0.5.4 logs missing {{#include}} files as ERROR but exits successfully.
    if "ERROR" in result.stderr:
        raise ValueError("mdBook logged an error; refusing incomplete documentation")
    config = tomllib.loads((source / "book/book.toml").read_text())
    redirects = config.get("output", {}).get("html", {}).get("redirect", {})
    decorate(output, metadata, redirects)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--output", type=Path)
    parser.add_argument("--prefix", default="/docs/")
    args = parser.parse_args()
    source = args.source.resolve()
    output = (args.output or source / "book/book").resolve()
    metadata = development_metadata(source)
    build_book(source, output, args.prefix, metadata)
    print(metadata["label"])


if __name__ == "__main__":
    main()
