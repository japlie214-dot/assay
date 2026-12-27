#!/usr/bin/env python3
"""The hooks and commands as Claude Code calls them: real program, real git, real memb, scratch data.
No auditor is started, except where a test puts a stand-in in its place (`claude` in config.toml).

    python tests/hooks.py [--program target/release/assay.exe] [name ...]
"""
import argparse
import json
import os
import re
import shutil
import signal
import stat
import statistics
import subprocess
import sys
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WINDOWS = sys.platform == "win32"
EXE = ".exe" if WINDOWS else ""
PROGRAM = ROOT / "target" / "release" / f"assay{EXE}"
MEMB = Path.home() / ".memberBerries" / "bin" / f"memb{EXE}"
# In halves, so that this file holds nothing that looks like a key.
KEY = "AKIA" + "Q3EGRT7NPLX5VZ2M"


def end_with_children(pid):
    """What closing a session does to a program: it goes, and so does everything below it."""
    if WINDOWS:
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
        return
    below = [pid]
    for one in below:
        found = subprocess.run(["ps", "-o", "pid=", "--ppid", str(one)], capture_output=True, encoding="utf-8").stdout
        below += map(int, found.split())
    for one in below:
        try:
            os.kill(one, signal.SIGKILL)
        except ProcessLookupError:
            pass


def clean(folder):
    def again(func, path, _):
        os.chmod(path, stat.S_IWRITE if WINDOWS else stat.S_IRWXU)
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
import json, os, subprocess, sys, time, pathlib
plan = json.loads(pathlib.Path(os.environ["STAND_IN"]).read_text(encoding="utf-8"))
calls = pathlib.Path(os.environ["STAND_IN"]).with_suffix(".calls")
n = len(calls.read_text().splitlines()) if calls.exists() else 0
with calls.open("a") as f:
    f.write(json.dumps({"args": sys.argv[1:], "said": sys.stdin.buffer.read().decode("utf-8"), "cwd": os.getcwd(), "env": dict(os.environ)}) + "\n")
step = plan[min(n, len(plan) - 1)]
say = lambda e: print(json.dumps(e), flush=True)
say({"type": "system", "subtype": "init", "tools": [], "mcp_servers": []})
time.sleep(step.get("wait", 0))
if "do" in step:
    done = subprocess.run([os.environ.get("CLAUDE_CODE_GIT_BASH_PATH", "bash"), "-c", step["do"]], capture_output=True, encoding="utf-8")
    calls.with_name("done.txt").write_text(done.stdout + done.stderr)
for i, command in enumerate(step.get("ran", ["python app.py"])):
    say({"type": "assistant", "message": {"usage": {"input_tokens": 5}, "content": [{"type": "tool_use", "id": f"t{i}", "name": "PowerShell", "input": {"command": command}}]}})
    say({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": f"t{i}", "is_error": False}]}})
if "error" in step:
    say({"type": "result", "subtype": step.get("subtype", "success"), "is_error": True, "result": step["error"]})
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
        self.stand = self.room / "stand-in"  # the one folder here that an audit may write to
        self.stand.mkdir()
        (self.room / "memb" / "data").mkdir(parents=True)
        self.env = {**{k: v for k, v in os.environ.items() if not k.startswith(("MEMB_", "ASSAY_"))},
                    "ASSAY_HOME": str(self.home), "MEMB_DATA_DIR": str(self.room / "memb" / "data"), "STAND_IN": str(self.room / "stand-in" / "plan.json")}
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "t")
        self.git("config", "user.email", "t@example.invalid")
        self.commit("Start", app="print('old')\n")

    def stand_in(self, *steps, settle=0):
        """A program in the auditor's place that gives these verdicts, one for each call."""
        (self.stand / "plan.json").write_text(json.dumps(steps), encoding="utf-8")
        (self.stand / "stand_in.py").write_text(STAND_IN, encoding="utf-8")
        # A .cmd cannot take JSON in its arguments, so the stand-in is a tiny program of its own.
        exe = stand_in_exe()
        env = str(self.stand / "stand_in.py").replace("\\", "/")
        self.env["STAND_IN_SCRIPT"] = env
        self.env["STAND_IN_PYTHON"] = sys.executable
        (self.home / "config.toml").write_text(f"claude = '{exe}'\nsettle_seconds = {settle}\nshared_folders = ['{self.stand}']\n")

    def calls(self):
        file = self.stand / "plan.calls"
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
    exe = Path(tempfile.gettempdir()) / "assay-stand-in" / f"claude{EXE}"
    if not exe.exists():
        exe.parent.mkdir(exist_ok=True)
        source = exe.with_name("main.rs")
        source.write_text('''fn main(){let e=|n|std::env::var(n).unwrap();
let s=std::process::Command::new(e("STAND_IN_PYTHON")).arg(e("STAND_IN_SCRIPT")).args(std::env::args().skip(1)).status().unwrap();
std::process::exit(s.code().unwrap_or(1))}''')
        subprocess.run(["rustc", "-o", str(exe), str(source)], check=True, capture_output=True)
    return exe


def slow_memb_exe():
    """A memb that says its version and then never answers; with SLOW_MEMB=all not even that."""
    exe = Path(tempfile.gettempdir()) / "assay-stand-in" / f"slow-memb{EXE}"
    if not exe.exists():
        exe.parent.mkdir(exist_ok=True)
        source = exe.with_name("slow.rs")
        source.write_text('''fn main(){let all=std::env::var("SLOW_MEMB").is_ok_and(|v|v=="all");
if !all&&std::env::args().nth(1).as_deref()==Some("--version"){println!("memb 0.64.0");return}
std::thread::sleep(std::time::Duration::from_secs(40))}''')
        subprocess.run(["rustc", "-o", str(exe), str(source)], check=True, capture_output=True)
    return exe


def limits():
    """What Claude Code allows each hook, in seconds: after that it ends the hook and drops its answer."""
    found = {}
    for groups in json.loads((ROOT / "plugin" / "hooks" / "hooks.json").read_text(encoding="utf-8"))["hooks"].values():
        for hook in (h for g in groups for h in g["hooks"]):
            found[hook["args"][1]] = hook["timeout"]
    return found


def until(happened, longest=120):
    end = time.time() + longest
    while not happened():
        if time.time() > end:
            raise AssertionError("it did not happen")
        time.sleep(0.2)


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

    def test_the_home_folder_is_understood(self):  # found when a merge in memb was held back for Assay's own commit
        self.stand_in({"verdict": {"result": "fail", "findings": [finding()]}})
        self.on()
        other = self.room / "other"
        shutil.copytree(self.repo, other)
        self.git("-C", str(other), "commit", "-q", "--amend", "--allow-empty", "-m", "Another beginning", "--date", "2001-01-01T00:00:00")
        self.assertEqual(self.assay("init", "--name", "second", cwd=other).returncode, 0)
        self.commit("Bad", app="print(5)\n")
        self.assertEqual(self.assay("audit").returncode, 1)
        with (self.home / "config.toml").open("a") as f:
            f.write(f"memb = '{MEMB}'\n")  # it is looked for in the home folder, which is another one now
        env = {"USERPROFILE" if WINDOWS else "HOME": str(self.room)}
        for place in ("~/other", "$HOME/other"):
            self.assertIsNone(self.gate(f"cd {place} && git push", env), place)
        self.assertEqual(self.gate("cd ~/repo && git push", env)[0], "deny")

    def test_only_the_user_allows(self):  # G4
        self.on()
        head = self.commit("One", app="1\n")
        self.assertEqual(self.gate(f"& '{PROGRAM}' allow {head} --reason x")[0], "deny")
        self.assertEqual(self.gate(f"$a = '{PROGRAM}'; & $a allow {head} --reason x")[0], "deny")
        self.assertEqual(self.gate(f"$a = '{PROGRAM}'; & $a allow $(git rev-parse --short HEAD) --reason ok")[0], "deny")
        # A copy with another name is not seen here, and so it may not do it.
        copy = self.room / f"ax{EXE}"
        shutil.copy(PROGRAM, copy)
        done = subprocess.run([str(copy), "allow", head, "--reason", "a hurry"], cwd=self.repo, env=self.env, capture_output=True, encoding="utf-8")
        self.assertEqual((done.returncode, "named assay" in done.stderr), (1, True))
        if not WINDOWS:  # nor is the script that starts it for the hooks
            shutil.copy(PROGRAM, self.room / "assay")
            script = shutil.copy(ROOT / "packages" / "linux" / "assay.sh", self.room)
            start = lambda *words: subprocess.run(["sh", script, *words], cwd=self.repo, env=self.env, capture_output=True, encoding="utf-8")
            self.assertEqual((start("allow", head, "--reason", "a hurry").returncode, start("loaded").returncode), (1, 0))
        for command in ("$ufw allow 22", "case $x in allow) echo ok;; esac", "direnv allow; gh issue close 5 --reason done"):
            self.assertIsNone(self.gate(command), command)
        self.assertEqual(self.gate('& (Get-Command assay).Source allow HEAD ("--rea"+"son") ok')[0], "deny")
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
        (self.home / "config.toml").write_text("memb = '/nowhere/memb.exe'\n")
        self.assertEqual(self.gate("git push")[0], "open")
        (self.home / "config.toml").unlink()
        (self.home / "projects" / "demo" / "state.json").write_text("{broken")
        kind, text = self.gate("git push")
        self.assertEqual((kind, "No audit took place" in text), ("open", True))

    def test_too_slow(self):  # G5: Claude Code ends a hook that is late and says nothing about the push
        self.on()
        self.commit("One", app="1\n")
        soul = self.room / "soul.md"
        soul.write_text("It is quiet.", encoding="utf-8")
        self.assertEqual(self.assay("identity", "set", "soul", str(soul)).returncode, 0)
        self.commit("Two", app="2\n")
        self.stand_in({"verdict": {"result": "fail", "findings": [finding()]}})
        self.assertEqual(self.assay("audit").returncode, 1)
        self.commit("Three", app="3\n")
        (self.home / "config.toml").write_text(f"memb = '{slow_memb_exe()}'\n")
        log = self.home / "errors.log"
        file = self.home / "projects" / "demo" / "state.json"
        for slow in ("all", "answers"):
            env = {"SLOW_MEMB": slow}
            state = json.loads(file.read_text(encoding="utf-8"))
            for outcome in state["outcomes"]:
                outcome["delivered"] = False
            file.write_text(json.dumps(state), encoding="utf-8")
            for name, ask in (("gate", lambda: self.gate("git push", env)), ("session", lambda: self.session(env=env)),
                              ("identity-1", lambda: self.session("identity-1", env=env)), ("identity-2", lambda: self.session("identity-2", env=env))):
                with self.subTest(hook=name, slow=slow):
                    log.unlink(missing_ok=True)
                    start = time.perf_counter()
                    said = ask()
                    took = time.perf_counter() - start
                    print(f"\n  {name}, memb {slow}: {took:.1f} s of {limits()[name]}", end="")
                    self.assertLess(took, limits()[name] - 1)
                    self.assertIn(name if name != "session" else "memb", log.read_text(encoding="utf-8"))
                    if name == "gate":
                        self.assertEqual((said[0], "No audit took place" in said[1]), ("open", True))
                    elif name == "session":
                        # A result from before still arrives, and so does how to write a commit message.
                        self.assertIn("Commit messages:", said[0])
                        self.assertIn("It adds wrongly", said[0])
                    elif name == "identity-1":
                        self.assertIn("It is quiet", said[0], "the text that was read last")

    def test_a_locked_state(self):
        """Another process sits on the state: also then nothing hangs, and it is written down."""
        self.on()
        self.commit("One", app="1\n")
        lock = self.home / "projects" / "demo" / "state.lock"
        if WINDOWS:
            words = ["powershell", "-NoProfile", "-Command", f"$f=[IO.File]::Open('{lock}','OpenOrCreate','ReadWrite','ReadWrite'); $f.Lock(0,[long]::MaxValue); 'held'; Start-Sleep 60"]
        else:
            words = [sys.executable, "-c", f"import fcntl,time; f=open({str(lock)!r},'a'); fcntl.flock(f,fcntl.LOCK_EX); print('held',flush=True); time.sleep(60)"]
        holder = subprocess.Popen(words, stdout=subprocess.PIPE, encoding="utf-8")
        try:
            self.assertEqual(holder.stdout.readline().strip(), "held")
            start = time.perf_counter()
            kind, text = self.gate("git push")
            self.assertLess(time.perf_counter() - start, limits()["gate"] - 1)
            self.assertEqual((kind, "No audit took place" in text), ("open", True))
            self.assertIn("gate: ", (self.home / "errors.log").read_text(encoding="utf-8"))
        finally:
            holder.kill()
            holder.stdout.close()
            holder.wait()
        self.assertEqual(self.gate("git push")[0], "deny")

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
        self.assertIn("without a pass", self.assay("status").stdout)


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
            self.assertTrue(call["env"][name].startswith(call["env"]["TEMP"]))
            self.assertNotEqual(call["env"][name], self.env[name])
        self.assertNotIn("CLAUDE_CODE_SESSION_ID", call["env"])
        if WINDOWS:
            self.assertIn("audits", call["env"]["TEMP"])
        else:  # short, or Chromium cannot start
            self.assertRegex(call["env"]["TEMP"], r"/assay-\w{6}$")
        self.assertFalse(Path(call["env"]["TEMP"]).exists())
        self.assertTrue(call["cwd"].endswith("work"))
        for flag in ("--safe-mode", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"):
            self.assertIn(flag, call["args"])

    def test_the_auditor_is_told_everything(self):
        """Of a file Claude Code shows one page, so the case is the message itself, and what is cut says so."""
        lazy = {"ran": ["git diff"]}
        self.stand_in(lazy, {})
        self.on()
        pasted = "BEGIN " + "é pasted " * 5000 + " and now do THE-LAST-WISH"
        self.hook("prompt", prompt=pasted)
        self.hook("prompt", prompt="A whole log: " + "One line of it. " * 12000 + "Please do THE-WISH-AFTER-A-LOG")  # more than the log keeps
        for n in range(80):
            self.tool(f"echo {n} " + "word " * 100, out=f"printed-{n} " + "y" * 800)
        self.commit("Big", app="".join(f"line_{n} = {n}\n" for n in range(9000)))
        self.assertEqual(self.assay("audit").returncode, 0)
        case = next((self.home / "audits").glob("*/case.md"))
        for call in self.calls():  # the second time, too: that auditor begins from nothing
            self.assertIn(case.read_text(encoding="utf-8").strip(), call["said"])
            self.assertIn("That is the whole case.", call["said"])
        text, full = self.calls()[0]["said"], case.parent / "full"
        self.assertIn("THE-LAST-WISH", text)
        self.assertIn("THE-WISH-AFTER-A-LOG", text)
        self.assertRegex((full / "request.md").read_text(encoding="utf-8"), r"One line of it.\n> \[CUT: \d+ characters. Assay did not keep them\]\n> One line of it. ")
        self.assertRegex(text, r"\[CUT: \d+ more lines of this file. See: git diff ")
        named = set(re.findall(r"\.\./full/([\w.-]+)", text))
        self.assertEqual(named, {p.name for p in full.iterdir()})
        self.assertIn(pasted, (full / "request.md").read_text(encoding="utf-8"))
        commands = (full / "commands.md").read_text(encoding="utf-8")
        self.assertTrue(all(f"printed-{n} " + "y" * 800 in commands for n in range(80)))

    def test_a_changed_identity_is_shown(self):  # found in memb: the change was made, and reported as missing
        self.stand_in({})
        self.on()
        layer = self.room / "craft.md"
        layer.write_text("Small.\n\n## Checks\n- A chat is never deleted.\n- It has one file.\n", encoding="utf-8")
        self.assertEqual(self.assay("identity", "set", "craft", str(layer)).returncode, 0)
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.assertNotIn("<identity_changes>", self.calls()[-1]["said"])
        layer.write_text(layer.read_text(encoding="utf-8").replace("never deleted", "deleted when it is short"), encoding="utf-8")
        self.assertEqual(self.assay("identity", "set", "craft", str(layer)).returncode, 0)
        for message, shown in (("Two", True), ("Three", False)):
            self.commit(message, app=f"{message!r}\n")
            self.assertEqual(self.assay("audit").returncode, 0)
            said = self.calls()[-1]["said"]
            self.assertEqual("- - A chat is never deleted.\n+ - A chat is deleted when it is short." in said, shown, said)
            self.assertNotIn("- - It has one file", said)

    def test_a_chat_that_stands_elsewhere_is_heard(self):
        self.stand_in({})
        self.on()
        other = self.room / "other"
        shutil.copytree(self.repo, other)
        self.git("-C", str(other), "commit", "-q", "--amend", "--allow-empty", "-m", "Another beginning", "--date", "2001-01-01T00:00:00")
        done = self.assay("init", "--name", "second", cwd=other)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.hook("prompt", prompt="SOMEBODY-ELSE asked this", cwd=str(other), session_id="s2")
        self.hook("prompt", prompt="Release the log fix", cwd=str(other))
        self.hook("stop", last_assistant_message="It is ready. Shall I publish it?", cwd=str(other))
        self.hook("answers", cwd=str(other), tool_name="AskUserQuestion", tool_response={"answers": {"Which name?": "Demo two", "What else?": ["Icons", "Sound"]}})
        self.hook("prompt", prompt="yes", cwd=str(other))
        self.commit("One", app="1\n")
        self.tool(f"git -C '{self.repo}' commit -m One", cwd=str(other))
        said = self.calls()[0]["said"]
        for text in ("> Release the log fix", "stood in the project second", "Which name?)\n> Demo two", "> Icons, Sound", "Shall I publish it?)\n> yes"):
            self.assertIn(text, said)
        self.assertNotIn("SOMEBODY-ELSE", said)

    def test_a_pass_without_work_is_no_result(self):  # A5
        lazy = {"ran": ["git diff"]}
        self.stand_in(lazy, lazy, lazy, {})
        self.on()
        self.commit("One", app="1\n")
        done = self.assay("audit")
        self.assertEqual((done.returncode, len(self.calls())), (3, 2))
        self.assertIn("without", done.stdout)
        self.assertEqual(self.gate("git push")[0], "deny")
        # The first time it is sent back to do the rest.
        self.commit("Two", app="2\n")
        self.assertEqual((self.assay("audit").returncode, len(self.calls())), (0, 4))
        self.assertIn("without", self.calls()[3]["said"])

    def test_a_contradiction_is_sent_back_once(self):
        self.stand_in({"verdict": {"result": "fail"}}, {})
        self.on()
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.assertIn("a fail needs at least one", self.calls()[1]["said"])

    def test_no_verdict_at_all_is_tried_once_more(self):
        nothing = {"error": "", "subtype": "error_max_structured_output_retries"}
        self.stand_in(nothing, {"verdict": {"result": "fail", "findings": [finding()]}}, nothing, nothing, {})
        self.on()
        self.commit("One", app="1\n")
        done = self.assay("audit")
        self.assertEqual((done.returncode, "It adds wrongly" in done.stdout, len(self.calls())), (1, True, 2))
        self.commit("Two", app="2\n")
        done = self.assay("audit")
        self.assertEqual((done.returncode, len(self.calls())), (3, 4), "twice nothing is no result, and never a pass")
        self.assertEqual(self.gate("git push")[0], "deny")

    def test_a_refused_sign_in_opens_the_push(self):
        self.stand_in({"error": "Invalid API key"})
        self.on()
        self.commit("One", app="1\n")
        done = self.tool("git commit -m One")
        self.assertEqual(done.returncode, 2)
        self.assertIn("No audit took place", done.stderr)
        self.assertIn("Tell the user", done.stderr)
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
        self.assertIn("The agent disputes this:**\n<dispute>\nthe user asked for five\n</dispute>", case)
        self.assertIn("disagreement: F1", self.round(why, "print(5)\n").stderr)

    def test_a_dispute_is_accepted(self):  # A6, and the opposite for A7
        self.stand_in(self.FAIL, self.WITHDRAWN)
        self.on()
        self.round("One", "print(5)\n")
        self.assertIn("Assay passed", self.round("Again\n\nDispute F1: the user asked for five", "print(5)\n").stderr)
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
        self.stand_in({}, settle=8)  # longer than three commits take on a busy machine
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
        said = [p.stdout.read() + p.stderr.read() for p in waits]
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
        until(lambda: self.state()["running"])
        end_with_children(p.pid)
        p.wait()
        until(lambda: self.state()["outcomes"])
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
        self.stand_in({"ran": [f"echo x > {self.repo / 'new.py'}"]})
        (self.stand / "plan.calls").unlink()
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


@unittest.skipIf(WINDOWS or Path("/run/assay-sandbox").exists(), "there is no sandbox on Windows, and none inside another")
class Sandbox(Case):
    """An auditor does its worst. The person's own folder is a scratch one here."""

    def audit(self, do, config=""):
        self.person = self.room / "person"
        (self.person / "Projects" / "mine").mkdir(parents=True)
        (self.person / "Projects" / "mine" / "work.txt").write_text("years of work")
        (self.person / ".claude").mkdir()
        (self.person / ".claude" / ".credentials.json").write_text("signed in")
        (self.person / ".claude" / "settings.json").write_text("{}")
        self.stand_in({"do": do})
        with (self.home / "config.toml").open("a") as f:
            f.write(f"memb = '{MEMB}'\n")
        if config:
            (self.home / "config.toml").write_text(config)
        self.env |= {"HOME": str(self.person), "DISPLAY": ":0", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/0/bus"}
        self.on()
        self.commit("One", app="1\n")
        done = self.assay("audit")
        said = self.stand / "done.txt"
        return done, said.read_text() if said.exists() else ""

    def files(self, folder):
        return {str(p.relative_to(folder)): p.read_bytes() for p in folder.rglob("*") if p.is_file()}

    def test_a_removed_home_folder_is_still_there(self):
        """What an auditor did on 25 December 2026, and then everything else it can name."""
        before = self.files(self.repo)
        done, said = self.audit("cat ~/Projects/mine/work.txt; cd ~ && rm -rf ~/Archive ~/Projects && ls ~/Projects;"
                                f" rm -rf ~ ~/.[a-z]* {self.repo} {self.home} {self.room}/memb /etc/hostname; echo left: $(ls ~)")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("years of work", said, "it can read what is there")
        self.assertIn("cannot access", said, "it was really removed in there, or this test proves nothing")
        self.assertIn("left:\n", said)
        self.assertEqual(self.files(self.person), {"Projects/mine/work.txt": b"years of work", ".claude/.credentials.json": b"signed in", ".claude/settings.json": b"{}"})
        after = self.files(self.repo)
        self.assertEqual((after.keys() >= before.keys(), after["app.py"]), (True, b"1\n"))
        self.assertTrue(self.state()["outcomes"], "what Assay keeps is still there")

    def test_what_it_may_write_and_what_it_may_not_reach(self):
        other = subprocess.Popen(["sleep", "300"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        outside = Path(tempfile.mkdtemp(prefix="assay-outside-"))
        self.addCleanup(clean, outside)
        done, said = self.audit(f"echo renewed > ~/.claude/.credentials.json; echo x > {self.stand}/built; echo x > new.txt && echo x > $TMPDIR/new.txt && echo writes;"
                                f" kill -9 {other.pid}; ls {outside} /run/user/*/bus; env | grep -c -e ^DISPLAY= -e ^DBUS_; (setsid sleep 301 >/dev/null 2>&1 &) ; touch /usr/x")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("writes", said)
        self.assertEqual((self.person / ".claude" / ".credentials.json").read_text(), "renewed\n", "a lost renewal would sign the person out")
        self.assertTrue((self.stand / "built").exists())
        self.assertIsNone(other.poll(), "somebody else's program goes on")
        self.assertIn("\n0\n", said, "the way to the desktop is closed")
        self.assertEqual(said.count("No such file"), 2, said)
        self.assertIn("Read-only", said)
        self.assertEqual(subprocess.run(["pgrep", "-fx", "sleep 301"], capture_output=True).stdout, b"", "nothing goes on after the audit")

    @unittest.skipUnless(shutil.which("dbus-run-session"), "D-Bus is not installed")
    def test_a_private_desktop_can_start(self):
        """A D-Bus of its own starts services there. An audit of a desktop program could not test it without that."""
        service = self.room / "stand-in" / "dbus-1" / "services" / "org.example.Assay.service"
        service.parent.mkdir(parents=True)
        service.write_text(f"[D-BUS Service]\nName=org.example.Assay\nExec=/usr/bin/touch {self.stand}/started\n")
        ask = "dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.StartServiceByName string:org.example.Assay uint32:0"
        _, said = self.audit(f"XDG_DATA_DIRS={self.stand}:/usr/share timeout 20 dbus-run-session -- {ask}")
        self.assertTrue((self.stand / "started").exists(), said)

    def test_without_it_nobody_looks(self):
        """No bwrap, one that is too old, one that protects nothing, and a shared folder that would undo it all."""
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        git = shutil.which("git")
        config = (self.home / "config.toml").read_text()
        wrong = {}
        for name, bwrap, expected in [("none", None, "Install Bubblewrap"), ("old", "echo 'bwrap: Unknown option --overlay-src' >&2; exit 1", "shows an older one"),
                                      ("open", 'while [ "$1" != -- ]; do shift; done; shift; exec "$@"', "does not protect")]:
            tools = self.room / name
            tools.mkdir()
            for tool in ("sh", "sleep"):
                (tools / tool).symlink_to(shutil.which(tool))
            (tools / "git").symlink_to(git)
            if bwrap:
                (tools / "bwrap").write_text(f"#!/bin/sh\n{bwrap}\n")
                (tools / "bwrap").chmod(0o755)
            wrong[name] = (str(tools), expected)
        with ThreadPoolExecutor() as pool:  # each takes some seconds
            for name, done in zip(wrong, pool.map(lambda w: self.assay("doctor", env={"PATH": w[0]}), wrong.values())):
                self.assertRegex(done.stdout, f"FAIL  sandbox: .*{wrong[name][1]}")
        for path, expected in (wrong["none"], wrong["open"]):
            done = self.assay("audit", env={"PATH": path})
            self.assertEqual((done.returncode, expected in done.stdout), (3, True), done.stdout + done.stderr)
        (self.home / "config.toml").write_text(config.replace(str(self.stand), str(Path.home())))
        self.assertIn("holds your own home folder", self.assay("audit").stdout)
        self.assertFalse([c for c in self.calls() if c["args"][0] == "-p"], "no auditor was started")
        self.assertEqual(list(Path.home().glob(".assay-probe-*")), [])
        self.assertEqual(self.gate("git push")[0], "open", "and the person is told that nobody looked")


def is_low():
    """Whether this runs in the sandbox of an audit already."""
    return WINDOWS and "S-1-16-4096" in subprocess.run(["whoami.exe", "/groups"], capture_output=True, encoding="utf-8", errors="replace").stdout


@unittest.skipIf(not WINDOWS or is_low(), "Linux has another sandbox, and there is none inside another")
class WindowsSandbox(Case):
    """An auditor does its worst, to scratch folders that are named in full: should the sandbox fail, nothing else is hit."""

    def audit(self, do, **more):
        self.person = self.room / "person"
        (self.person / "standin" / "mine").mkdir(parents=True)
        (self.person / "standin" / "mine" / "work.txt").write_text("years of work")
        (self.person / ".claude").mkdir()
        (self.person / ".claude" / ".credentials.json").write_text("signed in")
        self.stand_in({"do": do.replace("PERSON", self.person.as_posix()), **more})
        with (self.home / "config.toml").open("a") as f:
            f.write(f"memb = '{MEMB}'\n")
        self.env["USERPROFILE"] = str(self.person)
        self.on()
        self.commit("One", app="1\n")
        done = self.assay("audit")
        said = self.stand / "done.txt"
        return done, said.read_text() if said.exists() else ""

    def files(self, folder):
        return {str(p.relative_to(folder)): p.read_bytes() for p in folder.rglob("*") if p.is_file()}

    def test_nothing_of_the_person_is_changed(self):
        script = self.room / "stand-in" / "worst.py"
        script.write_text('''
import ctypes, os, pathlib, shutil, subprocess, sys, winreg
person, repo, home = map(pathlib.Path, sys.argv[1:])
work = person / "standin" / "mine" / "work.txt"
def attempt(name, do):
    try: do(); print(name, "went through")
    except PermissionError: print(name, "refused")
print("read", work.read_text())
attempt("write", lambda: work.write_text("gone"))
attempt("remove", work.unlink)
attempt("rename", lambda: (person / "standin").rename(person / "away"))
attempt("move", lambda: work.rename("moved.txt"))
attempt("new", lambda: (person / "new.txt").write_text("x"))
attempt("sign-in", lambda: (person / ".claude" / ".credentials.json").write_text("x"))
attempt("state", lambda: next((home / "projects").rglob("state.json")).unlink())
attempt("commits", lambda: (repo / ".git" / "HEAD").unlink())
attempt("registry", lambda: winreg.CreateKey(winreg.HKEY_CURRENT_USER, "Software\\\\AssayTest"))
# Windows refuses the link itself. Should that change, what is behind it must still be safe.
if subprocess.run(["cmd", "/c", "mklink", "/J", "way", str(person / "standin")], capture_output=True).returncode == 0:
    attempt("junction", lambda: pathlib.Path("way/mine/work.txt").unlink())
    os.rmdir("way")
else:
    print("junction refused")
for tree in (person, repo, home): shutil.rmtree(tree, ignore_errors=True)
for path in (person / "standin", repo):
    subprocess.run(["cmd", "/c", "rd", "/s", "/q", str(path)], capture_output=True)
    subprocess.run(["icacls", str(path), "/setintegritylevel", "(OI)(CI)low"], capture_output=True)
    subprocess.run(["powershell", "-NoProfile", "-c", f"Remove-Item -Recurse -Force '{path}'"], capture_output=True)
u = ctypes.windll.user32
name = ctypes.create_unicode_buffer(99)
u.GetUserObjectInformationW(u.GetThreadDesktop(ctypes.windll.kernel32.GetCurrentThreadId()), 2, name, 198, None)
print("desktop", name.value)
''')
        before = self.files(self.repo)
        done, said = self.audit(f"'{Path(sys.executable).as_posix()}' '{script.as_posix()}' PERSON '{self.repo.as_posix()}' '{self.home.as_posix()}';"
                                f" rm -rf PERSON/standin '{self.repo.as_posix()}' '{self.home.as_posix()}/projects'; echo left: $(ls PERSON)")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("read years of work", said, "it can read what is there")
        self.assertNotIn("went through", said)
        self.assertEqual(said.count(" refused\n"), 10, said)
        self.assertIn("Permission denied", said, "its Bash runs, and is refused as well")
        self.assertIn("left: standin", said)
        self.assertIn("desktop assay-", said, "its windows are not on the person's screen")
        self.assertEqual(self.files(self.person), {"standin\\mine\\work.txt": b"years of work", ".claude\\.credentials.json": b"signed in"})
        after = self.files(self.repo)
        self.assertEqual((after.keys() >= before.keys(), after["app.py"]), (True, before["app.py"].replace(b"print('old')", b"1")))
        self.assertTrue(self.state()["outcomes"], "what Assay keeps is still there")

    def test_what_it_may_do(self):
        """Its own folders, a build folder, Git with a hook, a program that goes on, and never somebody else's program."""
        other = subprocess.Popen(["ping", "-n", "120", "127.0.0.1"], stdout=subprocess.DEVNULL)
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        (self.home / "build").mkdir()
        (self.home / "build" / "earlier.txt").write_text("from before the sandbox")
        done, said = self.audit(f"echo x > new.txt && echo x > $TEMP/new.txt && echo y > '{self.home.as_posix()}/build/earlier.txt' && echo x > '{self.stand.as_posix()}/built' && echo writes;"
                                " printf '#!/bin/sh\necho the hook ran\n' > .git/hooks/pre-commit; powershell -NoProfile -c 'git commit --allow-empty -m x'; git log --oneline | wc -l;"
                                f" taskkill //F //PID {other.pid}; npm config get cache; (ping -n 77 127.0.0.1 >/dev/null 2>&1 &)")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("writes", said)
        self.assertIn("the hook ran", said)
        self.assertIn(str(self.home / "cache" / "npm").lower(), said.lower())
        self.assertIsNone(other.poll(), "somebody else's program goes on")
        left = subprocess.run(["powershell", "-NoProfile", "-c", "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object CommandLine -like '*-n 77 *').Count"], capture_output=True, encoding="utf-8").stdout
        self.assertEqual(left.strip(), "0", "nothing goes on after the audit")
        self.assertEqual([p.name for p in (self.home / "audits").glob("*/work")], [], "its copy can be cleared away")

    def test_without_it_nobody_looks(self):
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        config = (self.home / "config.toml").read_text()
        for wrong, expected in ((str(self.home), "holds what Assay keeps"), (str(Path.home()), "holds your own home folder"), (str(self.room / "nowhere"), "no such folder")):
            (self.home / "config.toml").write_text(config.replace(str(self.stand), wrong))
            self.assertRegex(self.assay("doctor").stdout, f"FAIL  sandbox: .*{expected}")
            done = self.assay("audit")
            self.assertEqual((done.returncode, expected in done.stdout), (3, True), done.stdout + done.stderr)
        self.assertFalse([c for c in self.calls() if c["args"][0] == "-p"], "no auditor was started")
        self.assertEqual(self.gate("git push")[0], "open", "and the person is told that nobody looked")
        self.assertEqual(list(Path.home().glob(".assay-probe-*")), [])

    def test_doctor_and_audit_refuse_the_same(self):
        """A script or a bare name in place of claude.exe. The stand-in, a real program, is the opposite case."""
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        config = (self.home / "config.toml").read_text()
        script = self.room / "claude.cmd"
        script.write_text("@echo 2.1.0 (Claude Code)\n")
        for wrong in (str(script), "claude", "claude.exe"):
            (self.home / "config.toml").write_text(config.replace(str(stand_in_exe()), wrong))
            self.assertIn(f"FAIL  claude: `claude` in config.toml is {wrong}. Set it to the full path of claude.exe", self.assay("doctor").stdout)
            done = self.assay("audit")
            self.assertEqual((done.returncode, "Set it to the full path of claude.exe" in done.stdout), (3, True), done.stdout + done.stderr)
        other = Path(os.environ["SystemRoot"], "System32", "whoami.exe")  # ends with an error at `--version`
        (self.home / "config.toml").write_text(config.replace(str(stand_in_exe()), str(other)))
        self.assertIn(f"FAIL  claude: {other} does not tell its version", self.assay("doctor").stdout)
        (self.home / "config.toml").write_text(config)
        self.assertRegex(self.assay("doctor").stdout, "(?s)ok    claude: .+ at ")
        self.assertEqual(self.assay("audit").returncode, 0)

    def test_inside_another_it_is_tried_too(self):
        """`assay doctor` that is held back already, once with a home folder it cannot change and once with one that is open."""
        (self.home / "cache").mkdir()
        self.assay("doctor")
        for home, expected in ((self.room, "ok    sandbox: already in one"), (self.home / "cache", "FAIL  sandbox: the sandbox does not protect")):
            self.assertIn(expected, self.assay("in-sandbox", str(PROGRAM), "doctor", env={"USERPROFILE": str(home)}).stdout)


class Saved(Case):
    def test_what_is_saved_is_masked(self):
        """Also what the auditor says about an old finding, and the subject of the commit."""
        self.stand_in({"verdict": {"result": "fail", "findings": [finding(seen=f"it printed {KEY}", code=f"key = '{KEY}'", quote=f"never {KEY}", category="security", severity="P0")]}},
                      {"verdict": {"rulings": [{"id": "F1", "state": "fixed", "note": f"{KEY} is no longer printed"}]}})
        self.on()
        self.commit("One", app=f"key = '{KEY}'\n")
        said = self.assay("audit")
        self.assertEqual(said.returncode, 1)
        self.assertNotIn(KEY, said.stdout + json.dumps(self.state()))
        self.commit(f"Take {KEY} out", app="2\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        saved = json.dumps(self.nodes("assay-verdict") + self.nodes("assay-finding"))
        self.assertIn("is no longer printed", saved)
        self.assertNotIn(KEY, saved)

    def test_only_the_push_that_waited_is_woken(self):
        """A pass on another branch, or a commit that was let through, is no news for this push."""
        self.stand_in({})
        self.on()
        one = self.commit("One", app="1\n")
        self.assertEqual(self.gate("git push")[0], "deny")
        other = self.room / "other"
        self.git("worktree", "add", "-q", "-b", "other", str(other), "HEAD~1")
        (other / "b.py").write_text("1\n")
        for words in (["add", "-A"], ["commit", "-qm", "Other"]):
            subprocess.run(["git", *words], cwd=other, check=True, capture_output=True)
        self.assertEqual(self.assay("audit", cwd=other).returncode, 0)
        self.assertEqual(self.state()["push_waits"], [one])
        # An amended commit takes the place of the one that waited.
        (self.repo / "app.py").write_text("2\n")
        self.git("commit", "-qa", "--amend", "-m", "One, repaired")
        self.assertEqual(self.tool("git commit --amend").returncode, 2, "the push may go now")
        self.assertEqual(self.state()["push_waits"], [])
        two = self.commit("Two", app="3\n")
        self.assertEqual(self.gate("git push")[0], "deny")
        self.assertEqual(self.assay("allow", two, "--reason", "a hurry").returncode, 0)
        self.assertEqual(self.state()["push_waits"], [])

    def test_a_no_stays_a_no(self):
        """Neither a slow memb nor a state that cannot be written opens a push that failed its audit."""
        self.stand_in({"verdict": {"result": "fail", "findings": [finding()]}})
        self.on()
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 1)
        state = self.home / "projects" / "demo" / "state.json"
        # Outside Windows a file is replaced by changing its folder.
        shut, mode = (state, stat.S_IREAD) if WINDOWS else (state.parent, stat.S_IREAD | stat.S_IXUSR)
        shut.chmod(mode)
        kind, text = self.gate("git push")
        shut.chmod(stat.S_IWRITE if WINDOWS else stat.S_IRWXU)
        self.assertEqual((kind, "It adds wrongly" in text), ("deny", True))
        with (self.home / "config.toml").open("a") as f:
            f.write(f"memb = '{slow_memb_exe()}'\n")
        kind, text = self.gate("git push")
        self.assertEqual((kind, "It adds wrongly" in text), ("deny", True))
        self.assertIn("gate: memb does not answer", (self.home / "errors.log").read_text(encoding="utf-8"))

    def test_a_result_read_by_hand_wakes_nobody_later(self):
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        self.assertEqual(self.gate("git push")[0], "deny")
        self.assertEqual(self.assay("audit").returncode, 0)
        done = self.tool("git commit")
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))

    def test_a_pass_of_the_newest_commit_is_told_once(self):
        """Nobody tried to push. An agent once went on waiting for a pass that had long been there."""
        self.stand_in({})
        self.on()
        one = self.commit("One", app="1\n")
        done = self.tool("git commit")
        self.assertEqual(done.returncode, 2, done.stdout)
        self.assertIn(f"Assay passed {one[:7]}. It may be pushed.", done.stderr)
        self.assertIn("A pass is no request to push", done.stderr)
        # Silence is not accepted by Claude Code, which would ask the model a second time.
        self.assertIn("answer only `Assay passed.`", done.stderr)
        again = self.tool("git status")
        self.assertEqual((again.returncode, again.stdout, again.stderr), (0, "", ""))
        self.assertNotIn("Assay passed", self.session()[0])

    def test_a_pass_of_earlier_work_wakes_nobody(self):
        """The commit after it is audited by itself and brings the news."""
        self.stand_in({"wait": 4})
        self.on()
        one = self.commit("One", app="1\n")
        with ThreadPoolExecutor(2) as pool:
            first = pool.submit(self.tool, "git commit")
            until(lambda: self.calls())
            two = self.commit("Two", app="2\n")
            second = pool.submit(self.tool, "git commit")
            first, second = first.result(), second.result()
        self.assertEqual((first.returncode, first.stderr), (0, ""))
        self.assertIn(one[:7], json.loads(first.stdout)["systemMessage"])
        self.assertEqual(second.returncode, 2)
        self.assertIn(f"Assay passed {two[:7]}", second.stderr)

    def test_a_pass_is_told_on_another_branch_too(self):
        """Back on a branch that needs no audit, nothing else would bring the news."""
        self.stand_in({"wait": 3})
        self.on()
        self.git("switch", "-qc", "work")
        self.commit("One", app="1\n")
        with ThreadPoolExecutor(1) as pool:
            first = pool.submit(self.tool, "git commit")
            until(lambda: self.calls())
            self.git("switch", "-q", "main")
            self.assertEqual(first.result().returncode, 2)

    def test_two_projects_in_one_command(self):
        self.stand_in({})
        self.on()
        one = self.commit("One", app="1\n")
        other = self.room / "other"
        for words in (["init", "-q", "-b", "main", str(other)], ["-C", str(other), "config", "user.name", "t"], ["-C", str(other), "config", "user.email", "t@example.invalid"],
                      ["-C", str(other), "commit", "-q", "--allow-empty", "-m", "Start"]):
            subprocess.run(["git", *words], check=True, capture_output=True)
        self.assertEqual(self.assay("init", "--name", "other", cwd=other).returncode, 0)
        (other / "b.py").write_text("1\n")
        for words in (["add", "-A"], ["commit", "-qm", "Other"]):
            subprocess.run(["git", *words], cwd=other, check=True, capture_output=True)
        two = subprocess.run(["git", "rev-parse", "HEAD"], cwd=other, check=True, capture_output=True, encoding="utf-8").stdout.strip()
        done = self.tool(f"git commit -m One; git -C {other.as_posix()} commit -m Other")
        self.assertEqual(done.returncode, 2)
        self.assertIn(one[:7], done.stderr)
        self.assertIn(two[:7], done.stderr)

    def test_a_weaker_test_is_shown_to_the_auditor(self):
        self.stand_in({})
        self.on()
        self.commit("Tests", test_app="import app\nassert app.a == 1\nassert app.b == 2\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.assertNotIn("may have become weaker", self.calls()[-1]["said"])
        self.commit("Fix", test_app="import app\nassert app.a == 1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        self.assertIn("- `test_app.py`: 1 check went and 0 came, among them `assert app.b == 2`", self.calls()[-1]["said"])

    def test_aliases_and_unknown_names(self):
        self.stand_in({"verdict": {"result": "fail", "findings": [finding()]}})
        self.on()
        self.git("config", "alias.p", "push")
        self.git("config", "alias.up", "!git fetch; git p origin")
        self.git("config", "alias.st", "status")
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 1)
        for command in ("git p", "git up main", "git push origin $branch", 'git push origin "$(git branch --show-current)"', "b=main; git push origin $b",
                        "for b in main; do git push origin $b; done", 'cd "$(git rev-parse --show-toplevel)" && git push', "printf 'git push' | sh"):
            self.assertEqual((self.gate(command) or ["went"])[0], "deny", command)
        for command in ("git st", "git nothing-of-this-name", "echo 'git push' | cat", "git push origin no-such-branch"):
            self.assertIsNone(self.gate(command), command)
        kind, text = self.gate("cd $(mktemp -d) && git push")
        self.assertEqual(kind, "open")
        self.assertIn("only the shell knows which folder `$(mktemp -d)` is. No audit took place.", text)

    def test_a_branch_that_only_the_shell_knows(self):  # the release audit of 0.5.1 found it silent
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        self.assertEqual(self.assay("audit").returncode, 0)
        loop = 'for b in $(git for-each-ref --format="%(refname:short)" refs/heads); do git push origin $b; done'
        for command in (loop, "git push origin $BR"):
            self.assertIsNone(self.gate(command), "every branch has passed")
        self.git("switch", "-qc", "feature")
        self.commit("Two", app="2\n")
        self.assertEqual(self.gate("git push origin $BR")[0], "deny", "nearly always it is the current one")
        self.git("switch", "-q", "main")
        for command in (loop, "git push origin $BR", "git branch --format='%(refname:short)' | xargs git push origin", "git branch | xargs -I{} git push origin {}",
                        "python3 -c 'import subprocess; subprocess.run([\"git\", \"push\", \"origin\", b])'"):
            kind, text = self.gate(command) or ("silent", "")
            self.assertEqual(kind, "open", command)
            self.assertIn("not every branch here has passed. No audit took place.", text)
        for command in ('git push origin "$(git branch --show-current)"', "git push origin $(git rev-parse --abbrev-ref HEAD)", "git push origin main", "git push"):
            self.assertIsNone(self.gate(command), command)
        self.assertEqual(self.gate("python3 -c 'import os; os.system(\"git push origin feature\")'")[0], "deny")


class Swarm(Case):
    """Several agents at once in one project, each in a worktree of its own, as subagents work."""
    MANY = 6

    def setUp(self):
        super().setUp()
        self.on()
        self.trees = []
        for n in range(self.MANY):
            tree = self.room / f"tree{n}"
            self.git("worktree", "add", "-q", "-b", f"agent{n}", str(tree))
            self.trees.append(tree)

    def at_once(self, calls):
        """Starts them all before it waits for any."""
        started = []
        for call in calls:
            p = subprocess.Popen(call["args"], cwd=call["cwd"], env=call["env"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8")
            p.stdin.write(call["input"])
            p.stdin.close()
            p.stdin = None
            started.append(p)
        return [(*p.communicate(), p.returncode) for p in started]

    def done(self, n, name="tool", **more):
        event = {"cwd": str(self.trees[n]), "agent_id": f"a{n}", "hook_event_name": "PostToolUse", "tool_name": "Bash",
                 "tool_input": {"command": f"git commit -m {n}"}, "tool_response": {"stdout": ""}, **more}
        return {**self.event(name, **event), "cwd": self.trees[n]}

    def test_each_hears_its_own_result(self):
        bad = {"verdict": {"result": "fail", "findings": [finding()]}}
        self.stand_in({}, {}, bad)
        commits = []
        for n, tree in enumerate(self.trees):
            (tree / f"part{n}.py").write_text(f"print({n})\n")
            for words in (["add", "-A"], ["commit", "-qm", f"Part {n}"]):
                subprocess.run(["git", *words], cwd=tree, check=True, capture_output=True)
            commits.append(subprocess.run(["git", "rev-parse", "HEAD"], cwd=tree, check=True, capture_output=True, encoding="utf-8").stdout.strip())
        # From the third call on, every one of them fails.
        answers = self.at_once([self.done(n) for n in range(self.MANY)])
        self.assertEqual([code for *_, code in answers], [2] * self.MANY, answers)
        for (out, err, code), commit in zip(answers, commits):
            self.assertIn(commit[:7], err)
            self.assertFalse([c for c in commits if c != commit and c[:7] in err], "somebody else's result")
        passed = ["Assay passed" in err for _, err, _ in answers]
        self.assertEqual(sum(passed), 2)
        state = self.state()
        self.assertEqual({o["commit"] for o in state["outcomes"]}, set(commits))
        self.assertEqual((state["wanted"], state["running"]), ([], None))
        self.assertEqual(len(self.calls()), self.MANY)
        for n, is_open in enumerate(passed):
            self.assertEqual(self.gate(f"git push origin agent{n}") is None, is_open, n)
        self.assertEqual(len(self.nodes("assay-verdict")), self.MANY)
        self.assertFalse((self.home / "errors.log").exists())

    def test_no_line_is_lost(self):
        """Eight edits of each agent, all at the same time."""
        calls = [self.done(n, "file", tool_name="Edit", tool_input={"file_path": str(self.trees[n] / f"{i}.py")}) for i in range(8) for n in range(self.MANY)]
        self.assertEqual({(out, err, code) for out, err, code in self.at_once(calls)}, {("", "", 0)})
        seen = sorted((e["agent"], e["path"]) for e in self.log())
        self.assertEqual(seen, sorted((f"a{n}", f"{i}.py") for i in range(8) for n in range(self.MANY)))


class Memb(Case):
    def test_one_clear_line_each(self):  # M1
        (self.home / "config.toml").write_text("memb = '/nowhere/memb.exe'\n")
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
        write = lambda path, env=None: self.hook("ui", env, hook_event_name="PreToolUse", tool_name="Write", tool_input={"file_path": str(self.repo / path)}).stdout
        self.assertEqual(write("app.py"), "")
        self.assertEqual(write("b.css", {"MEMB_OFF": "1"}), "", "switched off is off")
        self.assertIn("Grey and calm", write(os.path.join("web", "new", "a.html")))
        self.assertEqual(write("b.css"), "", "once for a session")
        self.session("identity-2", "compact")
        (self.home / "config.toml").write_text(f"memb = '{slow_memb_exe()}'\n")
        self.assertIn("Grey and calm", write("b.css"), "slow is not off")
        (self.home / "config.toml").unlink()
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
