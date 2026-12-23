#!/usr/bin/env python3
"""Sets the version in Cargo.toml, Cargo.lock and plugin.json.

    python scripts/bump-version.py 0.2.0 | minor | patch

CHANGELOG.md must have the entry already: what changed is written before it gets a number.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main():
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    old = re.search(r'^version = "(\d+)\.(\d+)\.(\d+)"', cargo, re.M)
    major, minor, patch = map(int, old.groups())
    wanted = sys.argv[1] if len(sys.argv) == 2 else ""
    new = {"minor": f"{major}.{minor + 1}.0", "patch": f"{major}.{minor}.{patch + 1}"}.get(wanted, wanted)
    if not re.fullmatch(r"\d+\.\d+\.\d+", new):
        sys.exit(__doc__)
    if f"## {new}" not in (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"):
        sys.exit(f"CHANGELOG.md has no '## {new}' entry yet; write it first")
    for path, pattern in ((ROOT / "Cargo.toml", r'^(version = ")[^"]+'), (ROOT / "plugin" / ".claude-plugin" / "plugin.json", r'("version": ")[^"]+')):
        text = re.sub(pattern, rf"\g<1>{new}", path.read_text(encoding="utf-8"), count=1, flags=re.M)
        path.write_text(text, encoding="utf-8", newline="\n")
    subprocess.run(["cargo", "update", "--workspace", "--offline"], cwd=ROOT, check=True, capture_output=True)
    print(f"{'.'.join(old.groups())} -> {new}")


main()
