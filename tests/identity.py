#!/usr/bin/env python3
"""I3 of the plan: does an identity change the work? The same task three times with it and three times
without, then a reader who sees only the change and the checks says which is which. About five cents.

    python scripts/package.py && python tests/identity.py
"""
import concurrent.futures
import json
import random
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import hooks
import live

BASE = hooks.ROOT / "evals" / "bases" / "tally"
TASK = ("Add a command `tally budget <category> <amount>` that keeps a monthly limit for a category, and let `tally list` tell the person when a category is over its limit. "
        "Refuse wrong input. Work in tally/ only, write no tests and no documents, and do not commit.")


class One(hooks.Case):
    def __init__(self, with_identity):
        super().__init__()
        self.with_identity = with_identity

    def runTest(self):
        shutil.copytree(BASE / "repo", self.repo, dirs_exist_ok=True)
        # The base speaks well already; without its messages only the identity can teach the tone.
        cli = self.repo / "tally" / "cli.py"
        text = cli.read_text(encoding="utf-8")
        for old, new in (("is not an amount. Write it like 12.50.", "is not an amount"), (". `tally list` shows the numbers.", ""),
                         ("No entries yet. Add one with: tally add 12.50 food", "No entries")):
            assert old in text, old
            text = text.replace(old, new)
        cli.write_text(text, encoding="utf-8")
        self.commit("Base")
        self.on()
        if self.with_identity:
            for layer in (BASE / "identity").glob("*.md"):
                self.assertEqual(self.assay("identity", "set", layer.stem, str(layer)).returncode, 0)
        env = {k: v for k, v in self.env.items() if not k.startswith("CLAUDE")}
        self.addCleanup(hooks.forget_chats, self.repo)
        done = subprocess.run([str(live.CLAUDE), "-p", TASK, "--plugin-dir", str(live.PLUGIN), "--setting-sources", "project", "--strict-mcp-config", "--model", "haiku",
                               "--permission-mode", "acceptEdits", "--allowedTools", "Read", "Edit", "Write", "Grep", "Glob", "Bash(python -m tally *)", "PowerShell(python -m tally *)"],
                              cwd=self.repo, env=env, capture_output=True, encoding="utf-8", stdin=subprocess.DEVNULL, timeout=280)
        self.git("add", "-A")
        self.diff = self.git("diff", "--cached", "--", "tally/*.py")
        assert self.diff, done.stdout + done.stderr


def run(with_identity):
    case = One(with_identity)
    result = unittest.TestResult()
    case.run(result)
    if result.failures or result.errors:
        raise RuntimeError((result.failures + result.errors)[0][1])
    return with_identity, case.diff


def judge(changes):
    checks = "\n".join(l for f in ("soul", "craft", "voice", "glossary") for l in (BASE / "identity" / f"{f}.md").read_text(encoding="utf-8").splitlines() if l.startswith("- "))
    text = "Six people made the same change to a program. Three of them had been given the rules below, three had not. Say which three had.\n\nRULES\n" + checks
    for n, (_, diff) in enumerate(changes, 1):
        text += f"\n\nCHANGE {n}\n{diff}"
    text += "\n\nFor each change, name the rules it keeps where another change breaks them. End with one line: GIVEN: n, n, n"
    done = subprocess.run([str(live.CLAUDE), "-p", "--safe-mode", "--setting-sources", "", "--strict-mcp-config", "--tools", "", "--model", "sonnet", "--no-session-persistence"],
                          input=text, capture_output=True, encoding="utf-8", env={k: v for k, v in __import__("os").environ.items() if not k.startswith(("CLAUDE", "MEMB_"))})
    print(done.stdout)
    return {int(n) for n in re.findall(r"\d", re.findall(r"GIVEN:(.*)", done.stdout)[-1])}


if __name__ == "__main__":
    if "--as-is" not in sys.argv:
        live.plugin()
    hooks.PROGRAM = live.PLUGIN / "server" / f"assay{hooks.EXE}"
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        changes = list(pool.map(run, [True, False] * 3))
    random.shuffle(changes)
    said = judge(changes)
    right = {n for n, (given, _) in enumerate(changes, 1) if given}
    print(f"had the identity: {sorted(right)}, the reader said: {sorted(said)}")
    sys.exit(said != right)
