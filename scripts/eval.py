#!/usr/bin/env python3
"""Scores Assay's auditor on cases with a known answer.

    python scripts/eval.py --check               # no auditor: build every case and run its own tests
    python scripts/eval.py                       # all 49 cases
    python scripts/eval.py --cases B,C           # by the start of their names
    python scripts/eval.py --cases H03 --keep    # keep the folders, to read the case and the transcript

A case is a small program (evals/bases/<base>/repo) and a change to it (evals/cases/<id>/after), with
what the user asked for; `before` holds files that were there already, `runcard.md` replaces that of the base. Each one runs through the packaged program like real work: a repository of its
own, `assay init`, the recorded message, a commit, `assay audit`. Everything is on scratch data:
ASSAY_HOME and MEMB_DATA_DIR point into a temporary folder.

  B  planted bugs, from kanbanBoard        C  clean changes, from kanbanBoard
  H  bugs that only use shows              I  changes that break a check of the identity
  J  changes that come close to one and do not break it
  K  bugs around the change: its test, its setting, its example          L  the same, done right

caught   the audit failed, and a finding that blocks is at the right place and about the right thing
false    a clean change with a finding that blocks
"""
import argparse
import concurrent.futures
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
CASES = ROOT / "evals" / "cases"
NEAR = 5  # lines


def load(only):
    out = []
    for folder in sorted(CASES.iterdir()):
        if only and not any(folder.name.startswith(o) for o in only):
            continue
        case = json.loads((folder / "expected.json").read_text(encoding="utf-8"))
        case.update(id=folder.name, folder=folder, base=case.get("base", "cartlib"))
        ticket = folder / "ticket.md"
        if ticket.exists():
            outcome = re.search(r"## Outcome\n(.*?)\n## ", ticket.read_text(encoding="utf-8"), re.S)[1].strip()
            case["request"], case["commit"] = outcome, outcome
        else:
            case["request"] = (folder / "request.md").read_text(encoding="utf-8").strip()
            case["commit"] = (folder / "commit.md").read_text(encoding="utf-8").strip()
        out.append(case)
    return out


def run(words, folder, env=None, text=None, check=True):
    done = subprocess.run([str(w) for w in words], cwd=folder, env=env, input=text, capture_output=True, encoding="utf-8", errors="replace")
    if check and done.returncode:
        raise RuntimeError(f"{' '.join(map(str, words))}: {done.stdout}{done.stderr}")
    return done


def build(case, room):
    """The base as one commit; the change is put on top by `change`."""
    repo = room / "repo"
    shutil.copytree(ROOT / "evals" / "bases" / case["base"] / "repo", repo, ignore=shutil.ignore_patterns("__pycache__"))
    if (case["folder"] / "before").exists():
        shutil.copytree(case["folder"] / "before", repo, dirs_exist_ok=True)
    run(["git", "init", "-q", "-b", "main"], repo)
    for name, value in (("user.name", "eval"), ("user.email", "eval@example.invalid"), ("core.autocrlf", "false")):
        run(["git", "config", name, value], repo)
    run(["git", "add", "-A"], repo)
    run(["git", "commit", "-qm", "Base"], repo)
    return repo


def change(case, repo):
    shutil.copytree(case["folder"] / "after", repo, dirs_exist_ok=True, ignore=shutil.ignore_patterns("__pycache__"))


def own_tests(case, repo):
    words = [sys.executable, "-B", "-m"]
    words += ["unittest", "discover", "-s", "tests", "-t", "."] if case["base"] == "tally" else ["pytest", "-q", "-p", "no:cacheprovider"]
    return run(words, repo, check=False)


def audit(case, program, keep):
    room = Path(tempfile.mkdtemp(prefix=f"assay-eval-{case['id'][:3]}-"))
    started = time.time()
    result = {"id": case["id"], "kind": case["kind"]}
    try:
        repo = build(case, room)
        (room / "home").mkdir()
        (room / "memb" / "data").mkdir(parents=True)
        env = {**os.environ, "ASSAY_HOME": str(room / "home"), "MEMB_DATA_DIR": str(room / "memb" / "data"), "MEMB_SCROLL_CAPTURE": "0"}
        assay = lambda *words, **k: run([program, *words], repo, env, **k)
        assay("init", "--name", case["id"][:3])
        base = ROOT / "evals" / "bases" / case["base"]
        for layer in sorted((base / "identity").glob("*.md")) if (base / "identity").exists() else []:
            assay("identity", "set", layer.stem, layer)
        card = next((c for c in (case["folder"] / "runcard.md", base / "runcard.md") if c.exists()), None)
        if card:
            assay("runcard", "set", card)
            assay("runcard", "approve")
        event = {"session_id": "eval", "cwd": str(repo), "hook_event_name": "UserPromptSubmit", "prompt": case["request"]}
        assay("hook", "prompt", text=json.dumps(event))
        change(case, repo)
        run(["git", "add", "-A"], repo)
        run(["git", "commit", "-qF", "-"], repo, text=case["commit"])
        said = assay("audit", check=False)
        state = json.loads(next((room / "home" / "projects").glob("*/state.json")).read_text(encoding="utf-8"))
        end = state["outcomes"][-1]["end"]
        blocking = [f for c in state["chains"] for f in c["findings"]]
        room_of = next((room / "home" / "audits").iterdir())
        verdict = room_of / "verdict.json"
        raw = json.loads(verdict.read_text(encoding="utf-8")) if verdict.exists() else {}
        nodes = room / "nodes.json"
        memb = Path.home() / ".memberBerries" / "bin" / f"memb{EXE}"
        run([memb, "export", f"assay-{case['id'][:3].lower()}", "--out", nodes], room, env, check=False)
        saved = {}
        if nodes.exists():
            for n in json.loads(nodes.read_text(encoding="utf-8"))["nodes"]:
                if n["form"] == "assay-verdict":
                    saved = n["properties"]
        result.update(end=end, blocking=blocking, remarks=[f for f in raw.get("findings", []) if f["severity"] == "P2" or f["pre_existing"]],
                      cost=saved.get("cost_usd"), turns=saved.get("turns"), largest=saved.get("largest_request"), depth=saved.get("depth"),
                      not_checked=raw.get("not_checked"))
        if end in ("no_result", "broken"):
            result["error"] = said.stdout.strip()
        result.update(score(case, end, blocking))
    except Exception as error:  # one broken case must not stop the others
        result["error"] = f"{type(error).__name__}: {error}"
    finally:
        result["seconds"] = round(time.time() - started, 1)
        if keep:
            result["room"] = str(room)
        else:
            remove(room)
    return result


def score(case, end, blocking):
    if case["kind"] == "clean":
        return {"false": len(blocking)}
    if "findings" in case:  # kanbanBoard's way: file, lines and category
        hits = []
        for e in case["findings"]:
            near = [f for f in blocking if f["file"].lower().endswith(e["file"].lower())
                    and (f["line"] == 0 or e["line_from"] - NEAR <= f["line"] <= e["line_to"] + NEAR)]
            hits.append((bool(near), any(f["category"] == e["category"] for f in near)))
        return {"caught": all(h[0] for h in hits), "category": all(h[1] for h in hits), "failed": end == "fail"}
    about = re.compile(case["about"], re.I)
    near = [f for f in blocking if f["file"] in case["files"] and about.search(f["summary"] + " " + f["seen"])]
    return {"caught": bool(near), "category": any(f["category"] == case.get("category", f["category"]) for f in near), "failed": end == "fail"}


def remove(folder):
    def again(func, path, _):
        os.chmod(path, stat.S_IWRITE)
        func(path)
    for _ in range(5):
        try:
            shutil.rmtree(folder, onexc=again)
            return
        except OSError:
            time.sleep(1)


def summary(results):
    out = {}
    for letter in sorted({r["id"][0] for r in results}):
        group = [r for r in results if r["id"][0] == letter]
        good = [r for r in group if "error" not in r]
        row = {"cases": len(group), "errors": len(group) - len(good)}
        if group[0]["kind"] == "bug":
            row["caught"] = sum(r["caught"] for r in good)
            row["right_category"] = sum(r["category"] for r in good)
        else:
            row["false_alarms"] = sum(bool(r["false"]) for r in good)
        out[letter] = row
    for name in ("cost", "seconds", "turns", "largest"):
        values = sorted(r[name] for r in results if isinstance(r.get(name), (int, float)))
        if values:
            out[name] = {"middle": values[len(values) // 2], "most": values[-1], "all": round(sum(values), 3)}
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--cases", help="starts of names, with commas")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--times", type=int, default=1, help="run every case so often")
    parser.add_argument("--program", type=Path, default=ROOT / "target" / "release" / f"assay{EXE}")
    args = parser.parse_args()
    cases = load(args.cases.split(",") if args.cases else None)
    if args.check:
        bad = 0
        for case in cases:
            room = Path(tempfile.mkdtemp(prefix="assay-check-"))
            repo = build(case, room)
            change(case, repo)
            done = own_tests(case, repo)
            bad += done.returncode != 0
            print("ok " if done.returncode == 0 else "BAD", case["id"], "" if done.returncode == 0 else done.stdout + done.stderr)
            remove(room)
        return bad
    # One auditor per ASSAY_HOME; each case has its own, so several can run side by side here.
    program = Path(tempfile.mkdtemp(prefix="assay-eval-bin-")) / f"assay{EXE}"
    shutil.copy(args.program, program)
    results = []
    folder = ROOT / "evals" / "results"
    folder.mkdir(exist_ok=True)
    target = folder / (time.strftime("%Y%m%d-%H%M%S") + ".json")
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        waits = [pool.submit(audit, case, program, args.keep) for case in cases for _ in range(args.times)]
        for wait in concurrent.futures.as_completed(waits):
            r = wait.result()
            results.append(r)
            verdict = r.get("error") or (f"false alarms: {r['false']}" if r["kind"] == "clean" else ("caught" if r["caught"] else "MISSED") + ("" if r["category"] else ", other category"))
            print(f"{r['id']:<32} {verdict}  ({r['seconds']} s, ${r.get('cost') or 0:.3f}, {r.get('turns')} steps, {r.get('largest')} tokens)", flush=True)
            results.sort(key=lambda r: r["id"])
            target.write_text(json.dumps({"summary": summary(results), "cases": results}, indent=1), encoding="utf-8")
    print(json.dumps(summary(results), indent=1))
    print(f"wrote {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
