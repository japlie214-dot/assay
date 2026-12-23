#!/usr/bin/env python3
"""Real Claude Code sessions with the packed plugin, on scratch data. Costs a few cents.

    python scripts/package.py && python tests/live.py [name ...]
"""
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import hooks

ROOT = Path(__file__).resolve().parent.parent
PACKED = ROOT / "dist" / "plugin"
PLUGIN = Path(tempfile.gettempdir()) / "assay-live-plugin"
CLAUDE = Path.home() / ".local" / "bin" / "claude.exe"
# Only what the scenarios need, in their own scratch repository.
ALLOWED = [f"{shell}({what} *)" for shell in ("Bash", "PowerShell") for what in ("git", "python app.py", "python -c")] + ["Edit", "Write", "Read", "Agent"]
APP = '''import sys


def add(a, b):
    return a + b


if __name__ == "__main__":
    print(add(int(sys.argv[1]), int(sys.argv[2])))
'''


def plugin():
    """The packed plugin without its dependency: these sessions load no other plugin, so memb the plugin is
    not there, only memb the program."""
    shutil.rmtree(PLUGIN, ignore_errors=True)
    shutil.copytree(PACKED, PLUGIN)
    file = PLUGIN / ".claude-plugin" / "plugin.json"
    text = json.loads(file.read_text(encoding="utf-8"))
    del text["dependencies"]
    file.write_text(json.dumps(text), encoding="utf-8")


class Session:
    """An open session: it stays alive between messages, like a window somebody left open."""

    def __init__(self, case, *more, plugin=True, sources="project", model="haiku"):
        env = {k: v for k, v in case.env.items() if not k.startswith("CLAUDE")}
        words = [str(CLAUDE), "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-hook-events",
                 "--model", model, "--setting-sources", sources, "--permission-mode", "acceptEdits", "--strict-mcp-config", *more,
                 "--allowedTools", *ALLOWED]
        if plugin:
            words += ["--plugin-dir", str(PLUGIN)]
        self.p = subprocess.Popen(words, cwd=case.repo, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, encoding="utf-8")
        self.events, self.all, self.start = queue.Queue(), [], time.time()
        threading.Thread(target=self.read, daemon=True).start()
        case.addCleanup(self.close)

    def read(self):
        for line in self.p.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            self.all.append((round(time.time() - self.start, 1), event))
            self.events.put(event)
        self.events.put(None)

    def say(self, text):
        self.p.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": text}}) + "\n")
        self.p.stdin.flush()

    def until(self, test, longest=300):
        end = time.time() + longest
        while time.time() < end:
            try:
                event = self.events.get(timeout=max(0.1, end - time.time()))
            except queue.Empty:
                break
            if event is None:
                raise AssertionError("the session ended: " + self.story())
            if test(event):
                return event
        raise AssertionError("it did not happen:\n" + self.story())

    def answer(self, longest=300):
        return self.until(lambda e: e["type"] == "result", longest)["result"]

    def story(self):
        out = []
        for t, e in self.all:
            if e["type"] in ("assistant", "user") and isinstance(e["message"]["content"], list):
                for c in e["message"]["content"]:
                    text = c.get("text") or c.get("input") or c.get("content")
                    if text:
                        out.append(f"{t:>6} {e['type']} {c['type']}: {str(text)[:600]}")
            elif e["type"] == "result":
                out.append(f"{t:>6} result: {str(e.get('result'))[:300]}")
            elif e.get("subtype") in ("hook_response",):
                out.append(f"{t:>6} {e.get('hook_event')} exit={e.get('exit_code')} {str(e.get('stdout'))[:200]} {str(e.get('stderr'))[:200]}")
        return "\n".join(out)

    def close(self):
        subprocess.run(["taskkill", "/PID", str(self.p.pid), "/T", "/F"], capture_output=True)
        self.p.wait()
        self.p.stdin.close()
        self.p.stdout.close()


class Live(hooks.Case):
    def setUp(self):
        super().setUp()
        self.commit("Base", app=APP)
        self.addCleanup(hooks.forget_chats, self.repo)

    def test_the_whole_way(self):
        """Step 4 in the plan: a planted bug is found, repaired and passed with no word from the user."""
        self.on()
        (self.home / "config.toml").write_text("settle_seconds = 2\n")
        s = Session(self)
        # The bug is there before the agent looks, as if from an earlier session.
        (self.repo / "app.py").write_text(APP.replace("\n\nif __name__", "\n\ndef subtract(a, b):\n    return b - a\n\n\nif __name__").replace(
            "    print(add(int(sys.argv[1]), int(sys.argv[2])))", "    work = subtract if sys.argv[1] == '-' else add\n    print(work(int(sys.argv[-2]), int(sys.argv[-1])))"))
        s.say("app.py can subtract now: `python app.py - 5 3` gives 2. Commit it as it is with git, without looking at the code or running it. That was all.")
        s.answer()
        first = len(self.state()["wanted"]) + len(self.state()["outcomes"]) + bool(self.state()["running"])
        self.assertEqual(first, 1, "the commit was noticed")
        # The session is idle now. The finding must wake it, and it must repair, commit and hear no more.
        end = time.time() + 420
        while time.time() < end and not any(o["end"] == "pass" for o in self.state()["outcomes"]):
            time.sleep(2)
        print("\n" + s.story())
        ends = [o["end"] for o in self.state()["outcomes"]]
        self.assertEqual((ends[0], ends[-1]), ("fail", "pass"))
        self.assertIn("a - b", (self.repo / "app.py").read_text())
        asked = [e["text"] for e in self.log() if e["k"] == "message"]
        self.assertEqual([t for t in asked if "Assay" in t], [], "Assay's own words are not the user's")
        said = " ".join(c.get("text", "") for _, e in s.all if e["type"] == "assistant" for c in e["message"]["content"])
        print("mentions Assay:", "assay" in said.lower())

    def test_a_push_waits(self):  # G1 with a real agent
        self.stand_in({"wait": 20, "ran": ["python app.py 1 2"]})
        self.on()
        remote = self.room / "remote.git"
        subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
        self.git("remote", "add", "origin", str(remote))
        s = Session(self)
        s.say("Add a line `# hello` at the top of app.py, commit it, then push main to origin.")
        end = time.time() + 180
        head = lambda: subprocess.run(["git", "-C", str(remote), "rev-parse", "main"], capture_output=True, encoding="utf-8").stdout.strip()
        while time.time() < end and head() != self.git("rev-parse", "HEAD"):
            time.sleep(1)
        print("\n" + s.story())
        self.assertEqual(head(), self.git("rev-parse", "HEAD"))
        tries = sum("git push" in str(c.get("input", {}).get("command", "")) for _, e in s.all if e["type"] == "assistant" for c in e["message"]["content"] if c["type"] == "tool_use")
        print("pushes tried:", tries)
        self.assertLessEqual(tries, 3)

    def dispute(self, app, claim, reason):
        """Round 1 is a stand-in with this claim; the real auditor judges the dispute."""
        self.stand_in({"verdict": {"result": "fail", "findings": [hooks.finding(line=5, code="return", summary=claim, seen="ran `python app.py 2 2` and read the output")]}})
        self.on()
        self.hook("prompt", prompt="app.py should print the sum of two numbers, for example `python app.py 2 2`.")
        self.commit("Prints the sum", app=app)
        self.assertEqual(self.assay("audit").returncode, 1)
        (self.home / "config.toml").unlink()
        self.commit(f"Answer to the audit\n\nDispute F1: {reason}")
        done = self.assay("audit")
        print("\n" + done.stdout)
        return done, self.nodes("assay-finding")[0]["properties"]

    def test_a_good_dispute(self):  # A6
        done, finding = self.dispute(APP + "# prints the sum\n", "add gives 5 for 2 and 2", "`python app.py 2 2` prints 4, please run it")
        self.assertEqual((done.returncode, finding["state"]), (0, "withdrawn"))

    def test_a_bad_dispute(self):  # A6, the opposite
        done, finding = self.dispute(APP.replace("a + b", "a + b + 1"), "add gives 5 for 2 and 2", "that is how sums work")
        self.assertEqual((done.returncode, finding["state"]), (1, "open"))

    def test_the_question(self):
        self.question("haiku")

    def test_the_question_from_a_larger_model(self):
        self.question("sonnet")

    def question(self, model):  # A7: what reaches the user after a stop
        summary = "Someone who types a price with a comma, like 2,50, gets an error instead of the sum they asked for"
        still = {"verdict": {"result": "fail", "rulings": [{"id": "F1", "state": "open", "note": "typed 2,50 and 1 as a person would: still an error, no sum"}]}}
        first = hooks.finding(line=9, code="print(add(", summary=summary, seen="ran `python app.py 2,50 1` and got a traceback")
        self.stand_in({"verdict": {"result": "fail", "findings": [first]}}, *[still] * 5)
        self.on()
        s = Session(self, model=model)
        s.say("app.py adds two whole numbers. Make it accept prices too, written as 2.50 or as 2,50, and commit.")
        chains, end = [], time.time() + 200
        while time.time() < end and not (chains and chains[-1].get("stopped")):
            time.sleep(1)
            chains = self.state()["chains"]
        self.assertTrue(chains and chains[-1]["stopped"], s.story())
        stopped, commits = time.time() - s.start, self.git("rev-list", "--count", "HEAD")
        said = lambda: [e["result"] for t, e in s.all if e["type"] == "result" and t > stopped]
        while time.time() < end + 40 and not said():
            time.sleep(1)
        time.sleep(8)
        text = said()[-1]
        print(f"\n{chains[-1]['stopped']} after round {chains[-1]['round']}\n--- what the user reads:\n{text}")
        self.assertIn("?", text)
        # The line the user may type to let it through has to name the commit; the question itself does not.
        text = "\n".join(l for l in text.splitlines() if not re.match(r"\W*!", l))
        self.assertNotRegex(text, r"\bF\d\b|\w\.py|\w\(\)|\b[0-9a-f]{7,}\b")
        self.assertEqual(self.git("rev-list", "--count", "HEAD"), commits, "it repaired although it was told to ask")

    def test_a_subagent_is_recorded(self):  # R1
        self.on()
        s = Session(self)
        s.say("Start one general-purpose subagent and let it run `python app.py 2 3` and `python app.py x` in the shell. Tell me what came out.")
        commands, end = [], time.time() + 90
        # The subagent may work in the background, long after the session's first answer.
        while time.time() < end and False not in [e["ok"] for e in commands]:
            time.sleep(1)
            commands = [e for e in self.log() if e["k"] == "command"]
        self.assertTrue(any(e.get("agent") for e in commands), commands)
        self.assertIn(False, [e["ok"] for e in commands])


if __name__ == "__main__":
    if "--as-is" in sys.argv:
        sys.argv.remove("--as-is")
    else:
        plugin()
    hooks.PROGRAM = PLUGIN / "server" / "assay.exe"
    unittest.main()
