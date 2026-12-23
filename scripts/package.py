#!/usr/bin/env python3
"""Packs the plugin and writes the marketplace entry that points at the packed file.

    python scripts/package.py                 # dist/: assay-<version>.zip, plugin/, marketplace.json, SHA256SUMS.txt, RELEASE.md
    python scripts/package.py --tag v0.1.0    # the same for a release: also .claude-plugin/marketplace.json, and the tag must agree
    python scripts/package.py --check         # no build: versions agree and the committed marketplace file is sound

The version is typed once, in Cargo.toml (scripts/bump-version.py writes it into plugin.json). URL and
sha256 come from the file that was just packed.
"""
import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "japlie214-dot/assay"
MARKETPLACE = ROOT / ".claude-plugin" / "marketplace.json"
PROGRAM = ROOT / "target" / "release" / "assay.exe"


def version():
    found = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
    plugin = json.loads((ROOT / "plugin" / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))["version"]
    if plugin != found:
        raise ValueError(f"plugin.json says {plugin} and Cargo.toml {found}")
    if f"## {found}" not in (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"):
        raise ValueError(f"CHANGELOG.md has no '## {found}' entry")
    return found


def marketplace(number, sha256):
    plugin = json.loads((ROOT / "plugin" / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))
    return {
        "name": "assay",
        "description": "Assay: checks every commit, and asks whether it is still true to the project.",
        "owner": {"name": REPO.split("/")[0]},
        "allowCrossMarketplaceDependenciesOn": ["memberberries"],
        "plugins": [{
            "name": plugin["name"], "description": plugin["description"], "version": number,
            "source": {"source": "archive", "url": f"https://github.com/{REPO}/releases/download/v{number}/assay-{number}.zip", "sha256": sha256},
        }],
    }


def check():
    number = version()
    if MARKETPLACE.exists():
        entry = json.loads(MARKETPLACE.read_text(encoding="utf-8"))["plugins"][0]
        if not re.fullmatch(r"[0-9a-f]{64}", entry["source"]["sha256"]) or f"v{entry['version']}/assay-{entry['version']}.zip" not in entry["source"]["url"]:
            raise ValueError("marketplace.json does not agree with itself")
    print(f"ok: version {number}")


def build(tag):
    number = version()
    if tag and tag != f"v{number}":
        raise ValueError(f"the tag {tag} is not v{number}")
    said = subprocess.run([str(PROGRAM), "--version"], capture_output=True, text=True, timeout=30).stdout.strip()
    if said != f"assay {number}":
        raise ValueError(f"{PROGRAM} says '{said}': build it again with cargo build --release --locked")
    dist = ROOT / "dist"
    folder = dist / "plugin"
    shutil.rmtree(folder, ignore_errors=True)
    shutil.copytree(ROOT / "plugin", folder, ignore=shutil.ignore_patterns("*.test.tsx", "types.tmp", "tsconfig.json"))
    (folder / "server").mkdir()
    shutil.copyfile(PROGRAM, folder / "server" / "assay.exe")
    for name in ("README.md", "THIRD-PARTY.md"):
        shutil.copyfile(ROOT / name, folder / name)
    archive = dist / f"assay-{number}.zip"
    with zipfile.ZipFile(archive, "w") as z:
        for path in sorted(p for p in folder.rglob("*") if p.is_file()):
            # A fixed time: the same files give the same sum.
            z.writestr(zipfile.ZipInfo(path.relative_to(folder).as_posix()), path.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(archive) as z:
        names = set(z.namelist())
        if z.testzip() or not {".claude-plugin/plugin.json", "hooks/hooks.json", "hooks/pane.tsx", "server/assay.exe", "skills/audit/SKILL.md"} <= names:
            raise ValueError("the packed file is not complete")
    sha = hashlib.sha256(archive.read_bytes()).hexdigest()
    text = json.dumps(marketplace(number, sha), indent=2) + "\n"
    (dist / "marketplace.json").write_text(text, encoding="utf-8", newline="\n")
    if tag:
        MARKETPLACE.parent.mkdir(exist_ok=True)
        MARKETPLACE.write_text(text, encoding="utf-8", newline="\n")
    (dist / "SHA256SUMS.txt").write_text(f"{sha}  {archive.name}\n", encoding="ascii", newline="\n")
    notes = re.search(rf"^## {re.escape(number)}\b[^\n]*\n(.*?)(?=^## |\Z)", (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"), re.M | re.S)
    (dist / "RELEASE.md").write_text(notes[1].strip() + "\n", encoding="utf-8", newline="\n")
    print(f"{archive.relative_to(ROOT)}  {archive.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--tag")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        check() if args.check else build(args.tag)
    except ValueError as error:
        sys.exit(f"package: {error}")
