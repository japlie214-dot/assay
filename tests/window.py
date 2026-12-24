#!/usr/bin/env python3
"""The pane in a real Claude Code window, read from the screen. Needs `pip install pyte` and
`pywinpty` on Windows, `ptyprocess` elsewhere.

    python tests/window.py
"""
import json
import re
import subprocess
import sys
import threading
import time
import unittest
import uuid
from pathlib import Path

import pyte

if sys.platform == "win32":
    from winpty import PtyProcess
else:
    from ptyprocess import PtyProcessUnicode as PtyProcess

sys.path.insert(0, str(Path(__file__).parent))
import hooks
import live

COLUMNS, ROWS = 190, 50


class Window:
    def __init__(self, case, *more):
        self.screen = pyte.Screen(COLUMNS, ROWS)
        self.stream = pyte.Stream(self.screen)
        env = {k: v for k, v in case.env.items() if not k.startswith("CLAUDE")}
        words = [str(live.CLAUDE), "--plugin-dir", str(live.PLUGIN), "--setting-sources", "project", "--strict-mcp-config", "--model", "haiku",
                 "--permission-mode", "acceptEdits", *(more or ["--session-id", self.new_chat(case)])]
        self.p = PtyProcess.spawn(words, cwd=str(case.repo), env=env, dimensions=(ROWS, COLUMNS))
        self.lock = threading.Lock()
        threading.Thread(target=self.read, daemon=True).start()
        case.addCleanup(self.close)

    @staticmethod
    def new_chat(case):
        case.chats.append(str(uuid.uuid4()))
        return case.chats[-1]

    def read(self):
        while True:
            try:
                text = self.p.read(65536)
            except (EOFError, OSError):
                return
            with self.lock:
                self.stream.feed(text)

    def text(self):
        with self.lock:
            return "\n".join(line.rstrip() for line in self.screen.display if line.strip())

    def keys(self, text, enter=True):
        self.p.write(text)
        time.sleep(0.7)
        if enter:
            self.p.write("\r")

    def until(self, pattern, longest=60):
        end = time.time() + longest
        while time.time() < end:
            if re.search(pattern, self.text()):
                return self.text()
            time.sleep(0.3)
        raise AssertionError(f"never on the screen: {pattern}\n{self.text()}")

    def ready(self):
        end = time.time() + 60
        while time.time() < end:
            text = self.text()
            if "Trust this folder" in text:
                # Only a person may answer that.
                raise unittest.SkipTest("Claude Code asks whether to trust this folder; open Claude Code in this project once")
            if re.search(r"accept edits|for shortcuts|\n[>❯]", text):
                time.sleep(3)  # the hooks of the session start
                return
            time.sleep(0.5)
        raise AssertionError("no prompt:\n" + text)

    def close(self):
        hooks.end_with_children(self.p.pid)


class Pane(hooks.Case):
    def setUp(self):
        """The window opens in this project, which the person who runs the test has trusted. What Assay and memb
        keep is scratch, as in every test."""
        super().setUp()
        self.repo = hooks.ROOT
        self.sheet = hooks.ROOT / "target" / "look.css"
        self.sheet.unlink(missing_ok=True)
        self.addCleanup(self.sheet.unlink, missing_ok=True)
        # The chats of a test do not belong among the person's own. This runs before the scratch data goes.
        self.chats = []
        self.addCleanup(self.forget_chats)

    def forget_chats(self):
        # Also those that began with /clear, whose names only the records know.
        records = (self.home / "projects").glob("*/sessions/*.json")
        for name in {*self.chats, *(r.stem for r in records)}:
            for chat in Path.home().glob(f".claude/projects/*/{name}*"):
                hooks.clean(chat) if chat.is_dir() else chat.unlink(missing_ok=True)

    def identity(self, layer, text):
        file = self.room / f"{layer}.md"
        file.write_text(text, encoding="utf-8")
        self.assertEqual(self.assay("identity", "set", layer, str(file)).returncode, 0)

    def test_pane(self):  # P1, P2, P3, P4, P5
        self.on()
        self.identity("soul", "It is quiet as snow.\n\n## Checks\n- It never speaks first.")
        self.identity("voice", "Short words.")
        self.identity("ui", "Grey and calm.\n\nApplies to: *.css")
        one = Window(self)
        one.ready()
        one.keys("/assay")
        screen = one.until(r"NOT IN THIS CHAT \(1\)")
        print("\n" + screen)
        self.assertRegex(screen, r"IDENTITY IN THIS CHAT \(2\)")
        self.assertRegex(screen, r"soul +at the start \d\d:\d\d")
        self.assertRegex(screen, r"ui +comes with the first interface file \(\*\.css\)")
        session = max((self.home / "projects" / "demo" / "sessions").glob("*.json"), key=lambda p: p.stat().st_mtime).stem

        # P5: a second chat has its own state.
        two = Window(self)
        two.ready()
        two.keys("/assay")
        two.until(r"IDENTITY IN THIS CHAT \(2\)")

        # P2: the first interface file brings the UI, while the pane stays open.
        one.keys("Use the Write tool, not the shell, to make a file target/look.css with exactly this line and nothing else: a { color: gray }")
        screen = one.until(r"IDENTITY IN THIS CHAT \(3\)", 90)
        self.assertRegex(screen, r"ui +with the first interface file \d\d:\d\d")
        self.assertNotIn("NOT IN THIS CHAT", screen)
        self.assertIn("NOT IN THIS CHAT (1)", two.text())

        # P3: somebody edits the identity; the next turn shows it, a compaction brings the new text.
        self.identity("soul", "It hums a little.\n\n## Checks\n- It never speaks first.")
        time.sleep(4)
        one.keys("Say ok.")
        print("\n" + one.until(r"changed since", 60))
        one.keys("/compact")
        end = time.time() + 120
        while time.time() < end and not ("again after compaction" in one.text() and "changed since" not in one.text()):
            time.sleep(1)
        print("\n" + one.text())
        self.assertIn("again after compaction", one.text())
        self.assertNotIn("changed since", one.text())

        # P1: the transcript holds the same text the record says.
        given = json.loads((self.home / "projects" / "demo" / "sessions" / f"{session}.json").read_text(encoding="utf-8"))["given"]
        self.assertEqual({g["layer"] for g in given}, {"soul", "voice"}, "the interface text went with the compaction")
        transcript = next(Path.home().glob(f".claude/projects/*/{session}.jsonl")).read_text(encoding="utf-8")
        for g in given:
            self.assertIn(g["text"], transcript)
        self.assertIn("Grey and calm", transcript)
        one.close()
        time.sleep(2)

        # P4: after a resume they are still listed, with their old time.
        again = Window(self, "--resume", session)
        again.ready()
        again.keys("/assay")
        screen = again.until(r"IDENTITY IN THIS CHAT \(2\)")
        self.assertRegex(screen, r"soul +at the start \d\d:\d\d, again after compaction")

    def test_clear(self):  # I1
        self.on()
        self.identity("soul", "It is quiet as snow.")
        w = Window(self)
        w.ready()
        w.keys("/assay")
        w.until(r"soul +at the start \d\d:\d\d")
        w.keys("/clear")
        time.sleep(4)
        w.keys("/assay")
        w.until(r"soul +after /clear \d\d:\d\d")
        w.keys("How quiet is this project? Answer from its identity in one short sentence.")
        w.until(r"●[^\n]*[Ss]now")

    def test_the_question(self):  # A7: after a stop, as the person sees it
        problem = hooks.finding(file="README.md", summary="Someone who types a price with a comma, like 2,50, gets an error instead of a sum",
                                seen="typed 2,50 and 1 into the program and got an error")
        still = {"verdict": {"result": "fail", "rulings": [{"id": "F1", "state": "open", "note": "typed it again: still an error"}]}}
        self.stand_in({"verdict": {"result": "fail", "findings": [problem]}}, *[still] * 4)
        self.on()
        for _ in range(5):
            self.assertEqual(self.assay("audit").returncode, 1)
        file = self.home / "projects" / "demo" / "state.json"
        state = self.state()
        self.assertEqual(state["chains"][0]["stopped"], "rounds")
        # As if the chat that waited had been closed: the next one hears of it.
        state["outcomes"][-1]["delivered"] = False
        file.write_text(json.dumps(state), encoding="utf-8")
        w = Window(self, "--session-id", Window.new_chat(self), "--disallowedTools", "Edit", "Write", "Bash", "PowerShell")
        w.ready()
        w.keys("Good morning. Is there anything I have to decide?")
        w.until(r"✻ \w+ for", 120)
        text = w.text()[w.text().index("have to decide?") + 15:].split("✻")[0]
        print("\n" + text)
        self.assertIn("?", text)
        text = "\n".join(l for l in text.splitlines() if "/server/assay" not in l and not l.strip().startswith("!"))
        self.assertNotRegex(text, r"\bF\d\b|README|\w\(\)|\b(?=[0-9a-f]*\d)[0-9a-f]{7}\b")

    def test_one_line_each(self):  # P6
        w = Window(self)
        w.ready()
        w.keys("/assay")
        off = w.until("switched off")
        self.assertNotIn("IN THIS CHAT", off)
        self.assertRegex(off, rf"PROJECT +{re.escape(hooks.ROOT.name)}")
        self.on()
        w.keys("/assay")
        w.until("no identity yet")
        (self.home / "config.toml").write_text("memb = '/nowhere/memb.exe'\n")
        w.keys("/assay")
        w.until("Assay needs memb")


if __name__ == "__main__":
    if "--as-is" in sys.argv:  # beside other tests, which use the same folder
        sys.argv.remove("--as-is")
    else:
        live.plugin()
    hooks.PROGRAM = live.PLUGIN / "server" / f"assay{hooks.EXE}"
    unittest.main()
