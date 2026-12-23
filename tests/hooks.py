#!/usr/bin/env python3
"""The hooks and commands as Claude Code calls them: real program, real git, real memb, scratch data.
No auditor is started, except where a test puts a stand-in in its place (`claude` in config.toml).

    python tests/hooks.py [--program target/release/assay.exe] [name ...]
"""
import argparse
import json
import os
import shutil
import stat
import statistics
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROGRAM = ROOT / "target" / "release" / "assay.exe"
MEMB = Path.home() / ".memberBerries" / "bin" / "memb.exe"
# In halves, so that this file holds nothing that looks like a key.
KEY = "AKIA" + "Q3EGRT7NPLX5VZ2M"


def clean(folder):
    def again(func, path, _):
        os.chmod(path, stat.S_IWRITE)
        func(path)
    for _ in range(10):
        try:
            return shutil.rmtree(folder, onexc=again)
        except OSError:
            time.sleep(0.5)


def forget_chats(repo):
    """Claude Code keeps the chats of a folder under its name; those of a scratch folder are nobody's."""
    if "assay-hooks-" in str(repo):
        name = "".join(c if c.isalnum() else "-" for c in str(repo))
        for folder in (Path.home() / ".claude" / "projects").glob(f"*{name[-40:]}"):
            clean(folder)


STAND_IN = r'''
import json, os, sys, time, pathlib
plan = json.loads(pathlib.Path(os.environ["STAND_IN"]).read_text(encoding="utf-8"))
calls = pathlib.Path(os.environ["STAND_IN"]).with_suffix(".calls")
n = len(calls.read_text().splitlines()) if calls.exists() else 0
with calls.open("a") as f:
    f.write(json.dumps({"args": sys.argv[1:], "cwd": os.getcwd(), "env": dict(os.environ)}) + "\n")
step = plan[min(n, len(plan) - 1)]
say = lambda e: print(json.dumps(e), flush=True)
say({"type": "system", "subtype": "init", "tools": [], "mcp_servers": []})
time.sleep(step.get("wait", 0))
for i, command in enumerate(step.get("ran", ["python app.py"])):
    say({"type": "assistant", "message": {"usage": {"input_tokens": 5}, "content": [{"type": "tool_use", "id": f"t{i}", "name": "PowerShell", "input": {"command": command}}]}})
    say({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": f"t{i}", "is_error": False}]}})
if "error" in step:
    say({"type": "result", "subtype": "success", "is_error": True, "result": step["error"]})
else:
    base = {"result": "pass", "summary": "Fine.", "findings": [], "rulings": [], "checked": [], "not_checked": ""}
    say({"type": "result", "subtype": "success", "is_error": False, "total_cost_usd": 0.01, "num_turns": 3, "structured_output": {**base, **step.get("verdict", {})}})
'''


def finding(**more):
    return {"id": "F1", "severity": "P1", "category": "correctness", "file": "app.py", "line": 1, "code": "", "summary": "It adds wrongly",
            "seen": "ran it with 2 and got 5", "quote": "", "pre_existing": False, "stops_person": False, **more}


class Case(unittest.TestCase):
    def setUp(self):
        self.room = Path(tempfile.mkdtemp(prefix="assay-hooks-"))
        self.addCleanup(clean, self.room)
        self.repo = self.room / "repo"
        self.repo.mkdir()
        self.home = self.room / "home"
        self.home.mkdir()
        (self.room / "memb" / "data").mkdir(parents=True)
        self.env = {**{k: v for k, v in os.environ.items() if not k.startswith(("MEMB_", "ASSAY_"))},
                    "ASSAY_HOME": str(self.home), "MEMB_DATA_DIR": str(self.room / "memb" / "data"), "STAND_IN": str(self.room / "plan.json")}
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "t")
        self.git("config", "user.email", "t@example.invalid")
        self.commit("Start", app="print('old')\n")

    def stand_in(self, *steps, settle=0):
        """A program in the auditor's place that gives these verdicts, one for each call."""
        (self.room / "plan.json").write_text(json.dumps(steps), encoding="utf-8")
        (self.room / "stand_in.py").write_text(STAND_IN, encoding="utf-8")
        runner = self.room / "claude.cmd"
        runner.write_text(f'@"{sys.executable}" "{self.room / "stand_in.py"}" %*\n')
        # A .cmd cannot take JSON in its arguments, so the stand-in is a tiny program of its own.
        exe = stand_in_exe()
        env = str(self.room / "stand_in.py").replace("\\", "/")
        self.env["STAND_IN_SCRIPT"] = env
        self.env["STAND_IN_PYTHON"] = sys.executable
        (self.home / "config.toml").write_text(f"claude = '{exe}'\nsettle_seconds = {settle}\n")

    def calls(self):
        file = self.room / "plan.calls"
        return [json.loads(l) for l in file.read_text().splitlines()] if file.exists() else []

    def git(self, *words):
        return subprocess.run(["git", *words], cwd=self.repo, capture_output=True, encoding="utf-8", check=True).stdout.strip()

    def commit(self, message, **files):
        for name, text in files.items():
            (self.repo / f"{name}.py").write_text(text, encoding="utf-8")
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", message)
        return self.git("rev-parse", "HEAD")

    def assay(self, *words, env=None, cwd=None):
        return subprocess.run([str(PROGRAM), *words], cwd=cwd or self.repo, env={**self.env, **(env or {})}, capture_output=True, encoding="utf-8", stdin=subprocess.DEVNULL)

    def on(self):
        done = self.assay("init", "--name", "demo")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def event(self, name, **event):
        event = {"session_id": "s1", "cwd": str(self.repo), **event}
        return {"args": [str(PROGRAM), "hook", name], "input": json.dumps(event), "cwd": self.repo, "env": self.env, "capture_output": True, "encoding": "utf-8"}

    def hook(self, name, env=None, **event):
        call = self.event(name, **event)
        call["env"] = {**call["env"], **(env or {})}
        return subprocess.run(**call)

    def tool(self, command, env=None, failed=None, out="", **more):
        event = {"tool_name": "Bash", "tool_input": {"command": command, "description": "d"}, "duration_ms": 12, **more}
        event |= {"hook_event_name": "PostToolUseFailure", "error": failed} if failed else {"hook_event_name": "PostToolUse", "tool_response": {"stdout": out, "stderr": ""}}
        return self.hook("tool", env, **event)

    def gate(self, command, env=None):
        """None when the command may go on in silence, else ("deny" | "open", text)."""
        done = self.hook("gate", env, hook_event_name="PreToolUse", tool_name="Bash", tool_input={"command": command})
        self.assertEqual(done.returncode, 0, done.stderr)
        if not done.stdout.strip():
            return None
        self.assertTrue(done.stdout.isascii())
        answer = json.loads(done.stdout)
        if answer["hookSpecificOutput"].get("permissionDecision") == "deny":
            return "deny", answer["hookSpecificOutput"]["permissionDecisionReason"]
        return "open", answer["systemMessage"]

    def session(self, part="session", source="startup", env=None):
        done = self.hook(part, env, hook_event_name="SessionStart", source=source)
        self.assertEqual(done.returncode, 0, done.stderr)
        answer = json.loads(done.stdout) if done.stdout.strip() else {}
        return answer.get("hookSpecificOutput", {}).get("additionalContext", ""), answer.get("systemMessage", "")

    def log(self):
        file = self.home / "projects" / "demo" / "log.jsonl"
        return [json.loads(l) for l in file.read_text(encoding="utf-8").splitlines()] if file.exists() else []

    def state(self):
        return json.loads((self.home / "projects" / "demo" / "state.json").read_text(encoding="utf-8"))

    def nodes(self, form):
        target = self.room / "nodes.json"
        target.unlink(missing_ok=True)
        subprocess.run([str(MEMB), "export", "assay-demo", "--out", str(target)], env=self.env, capture_output=True)
        return [n for n in json.loads(target.read_text(encoding="utf-8"))["nodes"] if n["form"] == form]


def stand_in_exe():
    """Rust compiles in a moment what a batch file cannot do: pass every argument on unchanged."""
    exe = Path(tempfile.gettempdir()) / "assay-stand-in" / "claude.exe"
    if not exe.exists():
        exe.parent.mkdir(exist_ok=True)
        source = exe.with_name("main.rs")
        source.write_text('''fn main(){let e=|n|std::env::var(n).unwrap();
let s=std::process::Command::new(e("STAND_IN_PYTHON")).arg(e("STAND_IN_SCRIPT")).args(std::env::args().skip(1)).status().unwrap();
std::process::exit(s.code().unwrap_or(1))}''')
        subprocess.run(["rustc", "-o", str(exe), str(source)], check=True, capture_output=True)
    return exe


class Recorder(Case):
    def test_everything_is_written_down(self):  # R1
        self.on()
        self.hook("prompt", hook_event_name="UserPromptSubmit", prompt="Please add a total – now")
        self.hook("file", hook_event_name="PostToolUse", tool_name="Edit", tool_input={"file_path": str(self.repo / "app.py")}, agent_id="a7")
        self.tool("python -m pytest", out="1 passed")
        self.tool("python -m pytest -k b", failed="Exit code 1\nE assert 1 == 2")
        self.hook("stop", hook_event_name="Stop", last_assistant_message="All done.")
        self.hook("prompt", prompt="<task-notification>\nAssay found a problem</task-notification>")
        kinds = [(e["k"], e.get("ok")) for e in self.log()]
        self.assertEqual(kinds, [("message", None), ("file", True), ("command", True), ("command", False), ("report", None)])
        entries = self.log()
        self.assertEqual((entries[0]["text"], entries[1]["path"], entries[1]["agent"]), ("Please add a total – now", "app.py", "a7"))
        self.assertIn("assert 1 == 2", entries[3]["tail"])

    def test_nothing_without_init(self):  # R4
        for name in ("prompt", "file", "tool", "stop", "gate", "ui", "session", "identity-1"):
            done = self.hook(name, prompt="x", last_assistant_message="x", tool_input={"command": "git push", "file_path": str(self.repo / "a.py")})
            self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""), name)
        self.assertEqual(list(self.home.iterdir()), [])

    def test_a_broken_event_stops_nobody(self):
        for name in ("tool", "gate", "session", "nonsense"):
            done = subprocess.run([str(PROGRAM), "hook", name], input="{not json", env=self.env, capture_output=True, encoding="utf-8")
            self.assertEqual((done.returncode, done.stdout), (0, ""))

    def test_a_reader_that_stops_early(self):
        p = subprocess.Popen([str(PROGRAM), "doctor"], env=self.env, cwd=self.repo, stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8")
        p.stdout.close()
        self.assertEqual(p.stderr.read(), "")
        p.stderr.close()
        self.assertEqual(p.wait(), 1)

    def test_time(self):  # R5
        self.on()
        calls = {
            "tool": dict(hook_event_name="PostToolUse", tool_input={"command": "ls"}, tool_response={"stdout": "x"}),
            "gate": dict(hook_event_name="PreToolUse", tool_input={"command": "cargo test"}),
            "file": dict(tool_input={"file_path": str(self.repo / "app.py")}),
            "ui": dict(tool_input={"file_path": str(self.repo / "app.py")}),
        }
        def middle(call):
            times = []
            for _ in range(50):
                start = time.perf_counter()
                subprocess.run(**call)
                times.append((time.perf_counter() - start) * 1000)
            return statistics.median(times)

        # Windows needs its time to start any program; what counts is what Assay adds.
        empty = middle({"args": [str(PROGRAM), "--version"], "capture_output": True})
        print(f"\n  starting a program: {empty:.0f} ms", end="")
        for name, event in calls.items():
            whole = middle(self.event(name, **event))
            print(f"\n  hook {name}: {whole:.0f} ms", end="")
            self.assertLess(whole - empty, 20, name)


class Gate(Case):
    def test_closed_until_it_passes(self):  # G1, G2, G3
        self.stand_in({})
        self.on()
        self.assertIsNone(self.gate("git push"), "nothing new since init")
        first = self.commit("One", app="print('one')\n")
        for command in ("git push", "git push origin main", "cd . && git push -u origin HEAD", "gh pr merge 3", "gh release create v1", f"git -C {self.repo.as_posix()} push"):
            kind, text = self.gate(command)
            self.assertEqual(kind, "deny", command)
            self.assertIn(first[:7], text)
        for command in ("git status", "git push --dry-run", "echo 'git push'", "git push origin --delete old"):
            self.assertIsNone(self.gate(command), command)
        done = self.tool("git commit -m One")
        self.assertEqual(done.returncode, 2, "somebody waits to push: " + done.stdout)
        self.assertIn("passed", done.stderr)
        self.assertIsNone(self.gate("git push"))
        self.commit("Two", app="print('two')\n")
        self.assertEqual(self.gate("git push")[0], "deny")

    def test_a_release_needs_the_whole_range(self):  # G3
        self.stand_in({})
        self.on()
        self.commit("One", store="x = 1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.git("tag", "v1.0.0")
        self.assertIsNone(self.gate("git push"))
        for command in ("git push origin v1.0.0", "git push --tags", "git push origin tag v1.0.0", "gh release create v1.0.0"):
            kind, text = self.gate(command)
            self.assertEqual((kind, "audit --release" in text), ("deny", True), command)
        self.assertEqual(self.assay("audit", "--release").returncode, 0)
        for command in ("git push origin v1.0.0", "git push --tags", "gh release create v1.0.0"):
            self.assertIsNone(self.gate(command), command)

    def test_only_the_user_allows(self):  # G4
        self.on()
        head = self.commit("One", app="1\n")
        self.assertEqual(self.gate(f"& '{PROGRAM}' allow {head} --reason x")[0], "deny")
        self.assertEqual(self.gate("git push")[0], "deny")
        self.assertNotEqual(self.assay("allow", head).returncode, 0)
        self.assertEqual(self.assay("allow", head[:8], "--reason", "a hurry").returncode, 0)
        self.assertIsNone(self.gate("git push"))

    def test_open_when_nothing_can_check(self):  # G5
        self.on()
        self.commit("One", app="1\n")
        for env in ({"MEMB_OFF": "1"}, {"MEMB_POCKETS": "0"}):
            kind, text = self.gate("git push", env)
            self.assertEqual(kind, "open")
            self.assertIn("No audit took place", text)
        (self.home / "config.toml").write_text("memb = 'C:/nowhere/memb.exe'\n")
        self.assertEqual(self.gate("git push")[0], "open")
        (self.home / "config.toml").unlink()
        (self.home / "projects" / "demo" / "state.json").write_text("{broken")
        kind, text = self.gate("git push")
        self.assertEqual((kind, "No audit took place" in text), ("open", True))

    def test_commit_and_push_at_once(self):
        self.on()
        self.assertIn("Commit first", self.gate("git add -A && git commit -m x && git push")[1])

    def test_published_work_is_left_alone(self):
        self.on()
        remote = self.room / "remote.git"
        subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
        self.commit("One", app="1\n")
        self.git("remote", "add", "origin", str(remote))
        self.git("push", "-q", "origin", "main")  # from the user's own terminal
        self.assertIsNone(self.gate("git push"))
        self.assertEqual(self.tool("git fetch").returncode, 0)
        self.assertEqual(self.state()["outcomes"], [])


class Audit(Case):
    def test_found_repaired_passed(self):
        self.stand_in({"verdict": {"result": "fail", "findings": [finding(line=40, code="print(5)")]}},
                      {"verdict": {"rulings": [{"id": "F1", "state": "fixed", "note": "ran it again, 4"}]}})
        self.on()
        self.hook("prompt", prompt=f"Add two and two. My key is {KEY}")
        self.commit("Adds", app="# sum\nprint(5)\n")
        done = self.tool("git commit -m Adds")
        self.assertEqual(done.returncode, 2)
        self.assertIn("app.py:2", done.stderr)
        self.assertIn("round 1 of 5", done.stderr)
        self.assertEqual(self.gate("git push")[0], "deny")
        self.commit("Adds right", app="# sum\nprint(4)\n")
        done = self.tool("git commit -m 'Adds right'")
        self.assertEqual(done.returncode, 2, "the agent tried to push before, so it hears that it may now")
        self.assertIsNone(self.gate("git push"))
        case = [p.read_text(encoding="utf-8") for p in sorted((self.home / "audits").glob("*/case.md"))]
        self.assertIn("Add two and two", case[0])
        self.assertIn("[REDACTED]", case[0])
        self.assertIn("Round: 2", case[1])
        self.assertIn("It adds wrongly", case[1])
        self.assertLess(case[1].index("Open findings"), case[1].index("What the user asked"))
        self.assertEqual([n["properties"]["state"] for n in self.nodes("assay-finding")], ["fixed"])
        self.assertEqual([n["properties"]["result"] for n in self.nodes("assay-verdict")], ["fail", "pass"])
        self.assertEqual([p.name for p in (self.home / "audits").glob("*/work")], [])
        everything = "".join(p.read_text(encoding="utf-8", errors="replace") for p in (self.home / "audits").rglob("*") if p.is_file())
        self.assertNotIn(KEY, everything)  # R3

    def test_the_auditor_is_alone(self):  # S1 as far as the call goes; evals/ and sterile.py do the rest
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        self.env["CLAUDE_CODE_SESSION_ID"] = "secret"
        self.assertEqual(self.assay("audit").returncode, 0)
        call = self.calls()[0]
        for name in ("MEMB_DATA_DIR", "ASSAY_HOME"):  # never the real ones, nor the session's
            self.assertIn("audits", call["env"][name])
            self.assertNotEqual(call["env"][name], self.env[name])
        self.assertNotIn("CLAUDE_CODE_SESSION_ID", call["env"])
        self.assertIn("audits", call["env"]["TEMP"])
        self.assertTrue(call["cwd"].endswith("work"))
        for flag in ("--safe-mode", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"):
            self.assertIn(flag, call["args"])

    def test_a_pass_without_work_is_no_result(self):  # A5
        self.stand_in({"ran": ["git diff"]})
        self.on()
        self.commit("One", app="1\n")
        done = self.assay("audit")
        self.assertEqual(done.returncode, 3)
        self.assertIn("without", done.stdout)
        self.assertEqual(self.gate("git push")[0], "deny")

    def test_a_contradiction_is_sent_back_once(self):
        self.stand_in({"verdict": {"result": "fail"}}, {})
        self.on()
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.assertIn("a fail needs at least one", self.calls()[1]["args"][1])

    def test_a_refused_sign_in_opens_the_push(self):
        self.stand_in({"error": "Invalid API key"})
        self.on()
        self.commit("One", app="1\n")
        done = self.tool("git commit -m One")
        self.assertEqual(done.returncode, 0)
        self.assertIn("No audit took place", json.loads(done.stdout)["systemMessage"])
        self.assertEqual(self.gate("git push")[0], "open")

    FAIL = {"verdict": {"result": "fail", "findings": [finding()]}}
    STILL = {"verdict": {"result": "fail", "rulings": [{"id": "F1", "state": "open", "note": "still gives 5"}]}}
    WITHDRAWN = {"verdict": {"rulings": [{"id": "F1", "state": "withdrawn", "note": "the user asked for 5"}]}}

    def round(self, message, text):
        self.commit(message, app=text)
        return self.tool("git commit")

    def test_a_repair_fails_twice(self):  # A7
        self.stand_in(self.FAIL, self.STILL, self.STILL, self.STILL, self.WITHDRAWN)
        self.on()
        said = [self.round(f"Try {n}", f"print(5)  # {n}\n") for n in range(3)]
        self.assertEqual([d.returncode for d in said], [2, 2, 2])
        self.assertIn("round 1 of 5", said[0].stderr)
        self.assertNotIn("did not work", said[0].stderr)
        self.assertIn("Your repair of F1 did not work. Do not patch it again", said[1].stderr)
        self.assertIn("If a repair would change what the user asked for, ask them first", said[1].stderr)
        self.assertNotIn("Ask the user one question", said[1].stderr)
        self.assertIn("it came back", said[2].stderr)
        self.assertIn("Ask the user one question", said[2].stderr)
        self.assertNotIn("Repair this and commit", said[2].stderr)
        # Nothing goes on by itself, and everybody says why.
        done = self.round("Try 4", "print(5)  # 4\n")
        self.assertEqual((done.returncode, done.stderr, len(self.calls())), (0, "", 3))
        for text in (self.gate("git push")[1], self.assay("status").stdout, self.assay("findings").stdout, self.assay("loaded").stdout):
            self.assertIn("it came back: two repairs of F1 did not hold", text)
        self.assertEqual(self.gate(f"'{PROGRAM}' allow HEAD --reason x")[0], "deny")
        # The user wants another round: from the start, with what is open.
        done = self.assay("audit")
        self.assertEqual(done.returncode, 1)
        self.assertIn("round 1 of 5", done.stdout)
        self.assertIn("It adds wrongly", done.stdout)
        case = sorted((self.home / "audits").glob("*/case.md"))[-1].read_text(encoding="utf-8")
        self.assertIn("### F1", case)
        self.assertEqual(self.round("Try 5", "print(5)  # 5\n").returncode, 2, "a push waited")
        self.assertEqual(self.nodes("assay-finding")[0]["properties"]["state"], "withdrawn")
        self.assertIsNone(self.gate("git push"))

    def test_other_work_is_no_failed_repair(self):  # A7; Assay found this in itself
        self.stand_in(self.FAIL, self.STILL)
        self.on()
        self.round("One", "print(5)\n")
        self.assertIn("Your repair of F1 did not work", self.round("Repair", "print(5)  # 2\n").stderr)
        # Another file, then no file at all: no second try, and the first is not told again.
        self.commit("Notes", notes="x = 1\n")
        said = [self.tool("git commit").stderr]
        self.commit("Nothing")
        said.append(self.tool("git commit").stderr)
        for text in said:
            self.assertIn("It adds wrongly", text)
            self.assertNotIn("did not work", text)
            self.assertNotIn("stops here", text)

    def test_a_dispute_is_upheld_twice(self):  # A7
        self.stand_in(self.FAIL, self.STILL, self.STILL)
        self.on()
        self.round("One", "print(5)\n")
        why = "Again\n\nDispute F1: the user asked\nfor five"
        second = self.round(why, "print(5)\n")
        self.assertNotIn("Ask the user one question", second.stderr)
        self.assertNotIn("Your repair", second.stderr)
        self.assertIn("did not agree with your dispute of F1", second.stderr)
        case = sorted((self.home / "audits").glob("*/case.md"))[1].read_text(encoding="utf-8")
        self.assertIn("The agent disputes this:** the user asked for five", case)
        self.assertIn("disagreement: F1", self.round(why, "print(5)\n").stderr)

    def test_a_dispute_is_accepted(self):  # A6, and the opposite for A7
        self.stand_in(self.FAIL, self.WITHDRAWN)
        self.on()
        self.round("One", "print(5)\n")
        self.assertEqual(self.round("Again\n\nDispute F1: the user asked for five", "print(5)\n").returncode, 0)
        self.assertIsNone(self.gate("git push"))

    def test_new_problems_until_round_five(self):  # A7
        steps = [self.FAIL]
        for n in range(2, 6):
            steps.append({"verdict": {"result": "fail", "findings": [finding(id=f"F{n}", summary=f"Problem {n}", code=f"x = {n}")],
                                      "rulings": [{"id": f"F{n - 1}", "state": "fixed", "note": "ran it again, right now"}]}})
        self.stand_in(*steps)
        self.on()
        said = [self.round(f"Try {n}", f"x = {n}\n").stderr for n in range(1, 6)]
        self.assertEqual(["Ask the user one question" in s for s in said], [False] * 4 + [True])
        self.assertIn("5 rounds in a row", said[4])

    def test_a_commit_that_waited_while_it_stopped(self):  # A7
        self.stand_in(self.FAIL, self.STILL, {**self.STILL, "wait": 4})
        self.on()
        for n in range(2):
            self.round(f"Try {n}", f"print(5)  # {n}\n")
        self.commit("Try 2", app="print(5)  # 2\n")
        call = self.event("tool", hook_event_name="PostToolUse", tool_input={"command": "git commit"}, tool_response={"stdout": ""})
        text = call.pop("input")
        call.pop("capture_output")
        p = subprocess.Popen(**call, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        p.stdin.write(text)
        p.stdin.close()
        for _ in range(100):
            if len(self.calls()) == 3:
                break
            time.sleep(0.2)
        done = self.round("Try 3", "print(5)  # 3\n")
        p.wait()
        self.assertEqual((done.returncode, len(self.calls())), (2, 3), "no fourth audit")
        self.assertIn("was not checked. Assay stops here", done.stderr)
        self.assertEqual(self.gate("git push")[0], "deny")

    def test_quick_commits_are_one_audit(self):  # A8
        self.stand_in({}, settle=3)
        self.on()
        waits = []
        for n in range(3):
            self.commit(f"Quick {n}", app=f"print({n})\n")
            call = self.event("tool", hook_event_name="PostToolUse", tool_input={"command": "git commit"}, tool_response={"stdout": ""})
            text = call.pop("input")
            call.pop("capture_output")
            p = subprocess.Popen(**call, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            p.stdin.write(text)
            p.stdin.close()
            waits.append(p)
            time.sleep(0.8)
        said = [p.stdout.read() for p in waits]
        for p in waits:
            p.wait()
            p.stdout.close()
            p.stderr.close()
        self.assertEqual(len(self.calls()), 1)
        self.assertEqual([bool(s.strip()) for s in said], [False, False, True], "only the last one speaks")
        case = next((self.home / "audits").glob("*/case.md")).read_text(encoding="utf-8")
        self.assertTrue(all(f"Quick {n}" in case for n in range(3)))
        self.assertIsNone(self.gate("git push"))

    def test_the_session_closes(self):  # A9
        self.stand_in({"wait": 3, "verdict": {"result": "fail", "findings": [finding()]}})
        self.on()
        self.commit("One", app="1\n")
        call = self.event("tool", hook_event_name="PostToolUse", tool_input={"command": "git commit"}, tool_response={"stdout": ""})
        text = call.pop("input")
        call.pop("capture_output")
        p = subprocess.Popen(**call, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        p.stdin.write(text)
        p.stdin.close()
        time.sleep(2)
        subprocess.run(["taskkill", "/PID", str(p.pid), "/T", "/F"], capture_output=True)
        p.wait()
        for _ in range(60):
            if self.state()["outcomes"]:
                break
            time.sleep(0.5)
        self.assertIn("It adds wrongly", self.session(source="resume")[0])
        self.assertNotIn("It adds wrongly", self.session()[0], "told once")

    def test_the_real_folder_is_not_touched(self):  # S5: others may edit it meanwhile
        self.stand_in({"wait": 2, "ran": ["python app.py"]})
        self.on()
        self.commit("One", app="1\n")
        p = subprocess.Popen([str(PROGRAM), "audit"], cwd=self.repo, env=self.env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, encoding="utf-8")
        time.sleep(1)
        (self.repo / "app.py").write_text("edited meanwhile")
        self.assertIn("passed", p.communicate()[0])
        self.assertEqual(p.returncode, 0)
        self.assertNotIn(str(self.repo).lower(), next((self.home / "audits").glob("*/case.md")).read_text(encoding="utf-8").lower())
        self.stand_in({"ran": [f"echo x > {self.repo}\\new.py"]})
        (self.room / "plan.calls").unlink()
        self.commit("Two", app="2\n")

    def test_amended_message_and_other_branches(self):
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        self.tool("git commit")
        self.git("checkout", "-q", "-b", "side", "HEAD~1")
        self.assertEqual(self.tool("git checkout").returncode, 0)
        self.assertEqual(len(self.calls()), 1, "an old commit is not new work")
        self.commit("Side", b="1\n")
        self.tool("git commit")
        self.assertEqual(len(self.calls()), 2)
        self.assertIsNone(self.gate("git push origin side"))
        self.assertIsNone(self.gate("git push origin main"))


class Memb(Case):
    def test_one_clear_line_each(self):  # M1
        (self.home / "config.toml").write_text("memb = 'C:/nowhere/memb.exe'\n")
        done = self.assay("init")
        self.assertEqual((done.returncode, len(done.stderr.strip().splitlines())), (1, 1))
        self.assertIn("needs memb", done.stderr)
        self.assertFalse((self.home / "projects.json").exists())
        (self.home / "config.toml").unlink()
        self.on()
        for env, word in (({"MEMB_OFF": "1"}, "MEMB_OFF"), ({"MEMB_POCKETS": "0"}, "MEMB_POCKETS")):
            context, message = self.session(env=env)
            self.assertEqual((context, len(message.splitlines())), ("", 1))
            self.assertIn(word, message)

    def test_a_result_waits_and_is_saved_once(self):  # M2
        self.stand_in({"verdict": {"result": "fail", "findings": [finding()]}})
        self.on()
        subprocess.run([str(MEMB), "pocket", "read-only", "assay-demo"], env=self.env, capture_output=True, check=True)
        self.commit("One", app="1\n")
        self.assertIn("waits to be saved", self.assay("audit").stdout)
        self.assertEqual((len(list((self.home / "outbox").glob("*.json"))), self.nodes("assay-verdict")), (1, []))
        kept = next((self.home / "outbox").glob("*.json")).read_text(encoding="utf-8")
        subprocess.run([str(MEMB), "pocket", "read-write", "assay-demo"], env=self.env, capture_output=True, check=True)
        self.session()
        self.assertEqual(len(self.nodes("assay-verdict")), 1)
        # The same again, as after a crash between saving and tidying up.
        (self.home / "outbox" / "again.json").write_text(kept, encoding="utf-8")
        self.session()
        self.assertEqual((len(self.nodes("assay-verdict")), len(self.nodes("assay-finding"))), (1, 1))
        self.assertEqual(list((self.home / "outbox").glob("*.json")), [])


class Identity(Case):
    def test_loading(self):  # I1, I2
        self.on()
        for layer, text in {"soul": "It is quiet.\n\n## Checks\n- It never speaks first.", "voice": "Short words – no noise.",
                            "ui": "Grey and calm.\n\nApplies to: web/**, *.css"}.items():
            file = self.room / f"{layer}.md"
            file.write_text(text, encoding="utf-8")
            done = self.assay("identity", "set", layer, str(file))
            self.assertEqual(done.returncode, 0, done.stderr)
        for source in ("startup", "clear", "compact"):
            self.assertIn("It never speaks first", self.session("identity-1", source)[0])
            voice = self.session("identity-2", source)[0]
            self.assertIn("Short words – no noise", voice)
            self.assertNotIn("Grey and calm", voice)
            self.assertIn("Commit messages:", self.session("session", source)[0])
        for part in ("identity-1", "identity-2", "session"):
            self.assertEqual(self.session(part, "resume")[0], "")
        write = lambda path: self.hook("ui", hook_event_name="PreToolUse", tool_name="Write", tool_input={"file_path": str(self.repo / path)}).stdout
        self.assertEqual(write("app.py"), "")
        self.assertIn("Grey and calm", write("web\\new\\a.html"))
        self.assertEqual(write("b.css"), "", "once for a session")
        for part in ("session", "identity-1", "identity-2"):
            self.session(part, "compact")
        self.assertIn("Grey and calm", write("b.css"))

    def test_a_second_text_replaces_the_first(self):
        self.on()
        file = self.room / "soul.md"
        for text in ("One.", "Two."):
            file.write_text(text)
            self.assay("identity", "set", "soul", str(file))
        self.assertEqual([n["desc"] for n in self.nodes("assay-identity")], ["Two."])

    def test_commands_answer(self):
        self.assertIn("not switched on", self.assay("status").stderr)
        self.on()
        for words in (["status"], ["findings"], ["findings", "--all"], ["identity"], ["identity", "check"], ["runcard"], ["stats"], ["doctor"], ["help"]):
            done = self.assay(*words)
            self.assertEqual((done.returncode, done.stderr), (0, ""), words)
            self.assertTrue(done.stdout.strip(), words)
        self.assertEqual(self.assay("nonsense").returncode, 1)
        self.assertEqual(self.assay("off").returncode, 0)
        self.commit("One", app="1\n")
        self.assertIsNone(self.gate("git push"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--program", type=Path, default=PROGRAM)
    args, rest = parser.parse_known_args()
    PROGRAM = args.program.resolve()
    unittest.main(argv=[sys.argv[0], *rest])
