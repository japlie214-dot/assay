"""Does Assay see a push exactly when a real shell runs one?

    python tests/shells.py --program target/release/assay.exe [--seed 1] [--count 200]

Random commands are put together from the pieces below and run in Bash (on Windows that of Git) and, on Windows, in PowerShell, where `git` is a
function that only writes a line. The gate is asked about the same commands. The other pieces do nothing but print."""
import argparse
import random
import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import hooks

BASH = [
    'git push',
    'echo a',
    "echo 'x; git push'",
    'echo "y; git push"',
    'echo a\\\\',
    'echo "p\\\\"',
    'echo "q\\""',
    "echo 'r\\'",
    'echo "`echo d`"',
    'echo "$(echo e)"',
    'echo "$(git push)"',
    'echo "`git push`"',
    "echo '$(git push)'",
    'echo "\\$(git push)"',
    'echo "\\`git push\\`"',
    'echo a\\;',
    "echo it\\'s",
    '# git push',
    'echo $((1<<2))',
    "echo 'a<<b'",
    'timeout 5 echo z',
    "eval 'git push'",
    '(git push)',
    '{ git push; }',
    'echo b # c; git push',
    'case x in x) echo c;; esac',
    'if true; then git push; fi',
    "cat <<'EOF'\ngit push\nEOF",
    "cat <<EOF >/dev/null\nit's\nEOF",
    'x="a b"',
    'echo "a \'b"',
    'echo \'a "b\'',
    'echo a\\ b',
    'echo "C:\\x\\\\"',
    'echo a \\\n  b',
    'true',
    "printf 'git push' | sh",
    "printf 'git push' | cat",
    "echo 'git push' | bash -e",
    'echo push | xargs git',
    "bash <<< 'git push'",
    "cat <<'EOF' | bash\ngit push\nEOF",
    "env -S 'git push'",
    'setsid -w git push',
    'find . -maxdepth 0 -exec git push \\;',
    "find . -maxdepth 0 -exec echo 'git push' {} \\;",
    '{ g=git; $g push; }',
    "{ c='git push'; $c; }",
    "{ c='git push'; echo \"$c\"; }",
    'for g in git; do $g push; done',
    "bash -c $'true\\ngit push'",
    '$(which git) push',
    "python3 -c 'import os; os.system(\"git push\")'",
    "python3 -c 'print(\"git push\")'",
]
POWERSHELL = [
    'git push',
    'echo a',
    "echo 'x; git push'",
    'echo "y; git push"',
    'echo "C:\\x\\"',
    "echo 'C:\\x\\'",
    'echo a\\',
    'echo "q`""',
    'echo `"',
    "echo `'",
    'echo "$(echo e)"',
    'echo "$(git push)"',
    "echo '$(git push)'",
    'echo "`$(git push)"',
    'echo "a``"',
    '# git push',
    "<# it's\ngit push #>",
    "iex 'git push'",
    '& { git push }',
    'if ($true) { git push }',
    "echo @'\ngit push\n'@",
    'echo @"\nit\'s\n"@',
    '$x = "a b"',
    'echo "a \'b"',
    'echo \'a "b\'',
    "echo 'it''s'",
    'echo "a""b"',
    'echo a `\n  b',
    'echo b # c; git push',
    'switch (1) { 1 { echo c } }',
]
RUN_BASH = """mkdir bin
printf '#!/bin/sh\\n[ "$1" != push ] || echo x >> "$RAN"\\n' > bin/git
chmod +x bin/git
export PATH="$PWD/bin:$PATH"
for n in $(seq 0 COUNT); do
  export RAN="$PWD/$n.ran"
  ( bash -n $n.txt 2>/dev/null || touch $n.bad; . ./$n.txt ) >/dev/null 2>&1 </dev/null
done
"""
RUN_POWERSHELL = """$folder = $PSScriptRoot
function git { Add-Content "$folder\\$n.ran" x }
for ($n = 0; $n -le COUNT; $n++) {
  $text = [IO.File]::ReadAllText("$folder\\$n.txt")
  try { $script = [scriptblock]::Create($text) } catch { Set-Content "$folder\\$n.bad" x; continue }
  try { & $script *> $null } catch {}
}
"""


BRACKETS = ["echo ')'", "echo '('", 'echo ")"', 'echo "("', 'echo "a) b"', "echo 'git push)'"]
INSIDE = {
    "Bash": ['echo "$({})"', 'echo "a) $({}) (b"', "echo $({})", "({})", "{{ {}; }}", 'x="$({})"', "if true; then {}; fi", 'echo "$( ({}) )"'],
    "PowerShell": ['echo "$({})"', 'echo "a) $({}) (b"', "echo $({})", "& {{ {} }}", '$x = "$({})"', "if ($true) {{ {} }}"],
}


def piece(dice, name, pieces, depth=0):
    """One command, or commands inside each other."""
    if depth < 3 and dice.random() < 0.35:
        inner = piece(dice, name, pieces, depth + 1)
        # A comment or a document needs lines of its own.
        if "\n" not in inner and "#" not in inner:
            # Two brackets in a row would be arithmetic in Bash.
            return dice.choice(INSIDE[name]).format(" " + inner if inner.startswith("(") else inner)
    # Inside another command a bracket in quotes is what is easily taken for its end.
    return dice.choice(BRACKETS if depth and dice.random() < 0.5 else pieces + BRACKETS)


def make(dice, name, pieces, between):
    text = piece(dice, name, pieces)
    for _ in range(dice.randint(0, 3)):
        # The end of a document must stand alone on its line.
        ends_document = text.endswith(("EOF", "'@", '"@'))
        text += ("\n" if ends_document else dice.choice(between)) + piece(dice, name, pieces)
    return text


class Shells(hooks.Case):
    def really(self, name, commands):
        """For each command whether it pushed; None where the shell does not accept it."""
        folder = self.room / name
        folder.mkdir()
        for n, command in enumerate(commands):
            (folder / f"{n}.txt").write_text(command + "\n", encoding="utf-8", newline="\n")
        if name == "Bash":
            (folder / "all.sh").write_text(RUN_BASH.replace("COUNT", str(len(commands) - 1)), newline="\n")
            bash = "bash"
            if hooks.WINDOWS:  # not the bash.exe of Windows, which starts Linux
                inside = Path(subprocess.run(["git", "--exec-path"], capture_output=True, encoding="utf-8", check=True).stdout.strip())
                bash = inside.parents[2] / "bin" / "bash.exe"
            subprocess.run([str(bash), "all.sh"], cwd=folder, timeout=300)
        else:
            (folder / "all.ps1").write_text(RUN_POWERSHELL.replace("COUNT", str(len(commands) - 1)))
            subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(folder / "all.ps1")], timeout=300)
        return [None if (folder / f"{n}.bad").exists() else (folder / f"{n}.ran").exists() for n in range(len(commands))]

    def test_same_as_the_real_shells(self):
        self.stand_in({})
        self.on()
        self.commit("One", app="1\n")
        dice = random.Random(SEED)

        def seen(case):
            name, command = case
            event = self.event("gate", hook_event_name="PreToolUse", tool_name=name, tool_input={"command": command})
            said = subprocess.run(**event).stdout
            # Under load memb may be too slow. Then the push goes on with a word, and it was seen all the same.
            return '"deny"' in said or "did not check this push" in said

        for name, pieces, between in (("Bash", BASH, ["; ", " && ", "\n", " | "]), ("PowerShell", POWERSHELL, ["; ", "\n"])):
            if name == "PowerShell" and not hooks.WINDOWS:
                continue
            commands = list(dict.fromkeys(make(dice, name, pieces, between) for _ in range(COUNT)))
            real = {(name, c): r for c, r in zip(commands, self.really(name, commands)) if r is not None}
            with ThreadPoolExecutor(4) as pool:
                said = dict(zip(real, pool.map(seen, real)))
            wrong = [case for case in real if real[case] != said[case]]
            print(f"\n  {name}: {len(real)} commands, {sum(real.values())} pushed, {len(wrong)} read wrongly", end="")
            with self.subTest(shell=name):
                self.assertGreater(sum(real.values()), COUNT // 10)
                self.assertEqual([("missed" if real[case] else "no push", case[1]) for case in wrong], [])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--program", type=Path, default=hooks.PROGRAM)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--count", type=int, default=200)
    args, rest = parser.parse_known_args()
    hooks.PROGRAM, SEED, COUNT = args.program.resolve(), args.seed, args.count
    unittest.main(argv=[sys.argv[0], *rest])
