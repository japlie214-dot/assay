#!/usr/bin/env python3
"""Packs the plugin and writes the marketplace entry that points at the packed file.
On Windows: `assay`. On Linux: `assay-linux`, also as a marketplace to install from on this machine.

    python scripts/package.py                 # dist/: assay-<version>.zip, plugin/, marketplace.json, SHA256SUMS.txt, RELEASE.md
    python scripts/package.py --linux-zip F   # on Windows: also an entry for the Linux package that was built elsewhere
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
WINDOWS = sys.platform == "win32"
PROGRAM = ROOT / "target" / "release" / ("assay.exe" if WINDOWS else "assay")
FILES = {".claude-plugin/plugin.json", "hooks/hooks.json", "hooks/pane.tsx", "skills/audit/SKILL.md"}


def version():
    found = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
    plugin = json.loads((ROOT / "plugin" / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))["version"]
    if plugin != found:
        raise ValueError(f"plugin.json says {plugin} and Cargo.toml {found}")
    if f"## {found}" not in (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"):
        raise ValueError(f"CHANGELOG.md has no '## {found}' entry")
    return found


def linux_text(name, text):
    """A file of the plugin as the Linux package has it: there the program is `server/assay`, and Claude
    Code starts it through `server/assay.sh`."""
    if name == "hooks/hooks.json":
        data = json.loads(text)
        for hook in (h for groups in data["hooks"].values() for g in groups for h in g["hooks"]):
            hook["args"] = [hook["command"].replace("assay.exe", "assay.sh"), *hook["args"]]
            hook["command"] = "sh"
        text = json.dumps(data, indent=2) + "\n"
    if name == ".claude-plugin/plugin.json":
        text = text.replace("Needs memb. Windows.", "Needs memb. Linux on x86-64.").replace('"name": "memb"', '"name": "memb-linux"')
    text = text.replace("[`${root}/server/assay.exe`,", "['sh', `${root}/server/assay.sh`,")
    text = text.replace("; in PowerShell put `& ` before the quoted path", "").replace("server/assay.exe", "server/assay")
    if "assay.exe" in text or "Windows." in text:
        raise ValueError(f"{name} still names the Windows program")
    return text


def linux_name(number):
    return f"assay-{number}-linux-x64.zip"


def entry(name, plugin, number, file, sha256):
    return {"name": name, "description": plugin["description"], "version": number,
            "source": {"source": "archive", "url": f"https://github.com/{REPO}/releases/download/v{number}/{file}", "sha256": sha256}}


def marketplace(number, sha256=None, linux_sha256=None):
    text = (ROOT / "plugin" / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8")
    plugins = []
    if sha256:
        plugins.append(entry("assay", json.loads(text), number, f"assay-{number}.zip", sha256))
    if linux_sha256:
        linux = json.loads(linux_text(".claude-plugin/plugin.json", text))
        plugins.append(entry("assay-linux", linux, number, linux_name(number), linux_sha256))
    return {
        "name": "assay",
        "description": "Assay: checks every commit, and asks whether it is still true to the project.",
        "owner": {"name": REPO.split("/")[0]},
        "allowCrossMarketplaceDependenciesOn": ["memberberries"],
        "plugins": plugins,
    }


def check():
    number = version()
    if MARKETPLACE.exists():
        for entry in json.loads(MARKETPLACE.read_text(encoding="utf-8"))["plugins"]:
            file = {"assay": f"assay-{entry['version']}.zip", "assay-linux": linux_name(entry["version"])}[entry["name"]]
            if not re.fullmatch(r"[0-9a-f]{64}", entry["source"]["sha256"]) or f"v{entry['version']}/{file}" not in entry["source"]["url"]:
                raise ValueError("marketplace.json does not agree with itself")
    if not WINDOWS:
        for path in (p for p in (ROOT / "plugin").rglob("*") if p.is_file() and not p.name.endswith(".test.tsx")):
            linux_text(path.relative_to(ROOT / "plugin").as_posix(), path.read_text(encoding="utf-8"))
    print(f"ok: version {number}")


def other_sha(number, package):
    """The sum of the Linux package that another machine built, after a look inside."""
    package = Path(package)
    with zipfile.ZipFile(package) as z:
        inside = json.loads(z.read(".claude-plugin/plugin.json"))["version"]
        if package.name != linux_name(number) or inside != number or z.read("server/assay")[:4] != b"\x7fELF":
            raise ValueError(f"{package.name} does not hold the Linux assay {number}")
    return hashlib.sha256(package.read_bytes()).hexdigest()


def build(tag, linux_zip):
    number = version()
    if not WINDOWS and (tag or linux_zip):
        raise ValueError("the marketplace file for a release is written on Windows, with --linux-zip")
    if tag and not linux_zip:
        raise ValueError("a release needs --linux-zip, or the entry for Linux would disappear")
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
    shutil.copyfile(PROGRAM, folder / "server" / PROGRAM.name)
    if not WINDOWS:
        for path in (p for p in folder.rglob("*") if p.is_file() and p.parent.name != "server"):
            name = path.relative_to(folder).as_posix()
            path.write_text(linux_text(name, path.read_text(encoding="utf-8")), encoding="utf-8")
        shutil.copyfile(ROOT / "packages" / "linux" / "assay.sh", folder / "server" / "assay.sh")
        for path in (folder / "server").iterdir():
            path.chmod(0o755)
    for name in ("README.md", "THIRD-PARTY.md"):
        shutil.copyfile(ROOT / name, folder / name)
    archive = dist / (f"assay-{number}.zip" if WINDOWS else linux_name(number))
    with zipfile.ZipFile(archive, "w") as z:
        for path in sorted(p for p in folder.rglob("*") if p.is_file()):
            # A fixed time: the same files give the same sum.
            info = zipfile.ZipInfo(path.relative_to(folder).as_posix())
            if not WINDOWS:
                info.create_system = 3  # Unix, so that the mode below counts
                info.external_attr = (0o100755 if path.parent.name == "server" else 0o100644) << 16
            z.writestr(info, path.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(archive) as z:
        names = set(z.namelist())
        if z.testzip() or not FILES | {f"server/{PROGRAM.name}"} <= names:
            raise ValueError("the packed file is not complete")
    sha = hashlib.sha256(archive.read_bytes()).hexdigest()
    sums = f"{sha}  {archive.name}\n"
    if WINDOWS:
        linux_sha = other_sha(number, linux_zip) if linux_zip else None
        if linux_sha:
            if Path(linux_zip).resolve() != (dist / linux_name(number)).resolve():
                shutil.copyfile(linux_zip, dist / linux_name(number))
            sums += f"{linux_sha}  {linux_name(number)}\n"
        made = marketplace(number, sha, linux_sha)
    else:
        made = marketplace(number, linux_sha256=sha)
        local_marketplace(dist / "linux-marketplace", folder, made)
    text = json.dumps(made, indent=2) + "\n"
    (dist / "marketplace.json").write_text(text, encoding="utf-8", newline="\n")
    if tag:
        MARKETPLACE.parent.mkdir(exist_ok=True)
        MARKETPLACE.write_text(text, encoding="utf-8", newline="\n")
    (dist / "SHA256SUMS.txt").write_text(sums, encoding="ascii", newline="\n")
    notes = re.search(rf"^## {re.escape(number)}\b[^\n]*\n(.*?)(?=^## |\Z)", (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"), re.M | re.S)
    (dist / "RELEASE.md").write_text(notes[1].strip() + "\n", encoding="utf-8", newline="\n")
    print(f"{archive.relative_to(ROOT)}  {archive.stat().st_size / 1e6:.1f} MB")


def local_marketplace(target, folder, made):
    """The same plugin as a marketplace on this machine, for a build that is not released."""
    shutil.rmtree(target, ignore_errors=True)
    shutil.copytree(folder, target / "assay")
    entry = {**made["plugins"][0], "source": "./assay"}
    (target / ".claude-plugin").mkdir()
    text = json.dumps({**made, "name": "assay-local", "plugins": [entry]}, indent=2) + "\n"
    (target / ".claude-plugin" / "marketplace.json").write_text(text, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--tag")
    parser.add_argument("--linux-zip")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        check() if args.check else build(args.tag, args.linux_zip)
    except ValueError as error:
        sys.exit(f"package: {error}")
