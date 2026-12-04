import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from docs_edit_server import EditSession, chapter_source


class ChapterSourceTests(unittest.TestCase):
    def test_editable_routes_follow_development_channel(self):
        with TemporaryDirectory() as directory:
            repo = Path(directory)
            source = repo / "book/src"
            site = repo / "book/site"
            source.mkdir(parents=True)
            (source / "SUMMARY.md").write_text("[Introduction](intro.md)\n", encoding="utf-8")
            (source / "intro.md").touch()
            for version, channel in [("docs", "release"), ("docs/dev", "development")]:
                book = site / version
                book.mkdir(parents=True)
                for chapter in ("intro.html", "index.html", "print.html"):
                    (book / chapter).touch()
                (book / "docs-version.json").write_text(json.dumps({"channel": channel}))
            for editable in ("/docs/dev/", "/docs/dev/intro.html"):
                self.assertEqual(chapter_source(repo, site, editable), "book/src/intro.md")
            for excluded in ("/docs/", "/docs/intro.html", "/docs/dev/print.html", "/docs/dev/../intro.html"):
                self.assertIsNone(chapter_source(repo, site, excluded))


class EditSessionTests(unittest.TestCase):
    @patch("docs_edit_server.Thread")
    @patch("docs_edit_server.subprocess.run")
    def test_resumes_only_the_thread_started_for_this_editor(self, run, _worker):
        thread_id = "12345678-9999-4444-aaaa-123456789abc"
        events = [
            {"type": "thread.started", "thread_id": thread_id},
            {"type": "item.completed", "item": {"type": "agent_message", "text": "Updated."}},
        ]
        run.return_value = subprocess.CompletedProcess(
            [], 0, stdout="\n".join(map(json.dumps, events)), stderr="",
        )
        repo = Path("/primary")
        session = EditSession(repo, "codex")
        request = {
            "page": "/docs/intro.html",
            "source": "book/src/intro.md",
            "section": "Introduction",
            "paragraph": "Old paragraph.",
            "position": "2",
            "prompt": "Make this shorter.",
        }
        with patch("builtins.print"):
            self.assertEqual(session.run_codex(request), "Updated.")
            self.assertEqual(session.run_codex(request), "Updated.")
        first, second = run.call_args_list
        self.assertEqual(first.args[0][-3:], ["exec", "--json", "-"])
        self.assertEqual(second.args[0][-5:], ["exec", "resume", thread_id, "--json", "-"])
        self.assertEqual(first.kwargs["cwd"], repo)
        self.assertIn(json.dumps("Old paragraph."), first.kwargs["input"])
        self.assertTrue(first.kwargs["input"].endswith("User request\nMake this shorter.\n"))


if __name__ == "__main__":
    unittest.main()
