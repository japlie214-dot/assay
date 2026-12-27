# Assay

A Claude Code plugin that checks every commit the way a careful person would. It reads the change, runs the tests, uses the software by hand, and asks one more question that tests cannot answer: **is this still true to what the project wants to be?**

You work as usual. After each commit an auditor starts in the background: a clean Claude Code process of its own, without your plugins, settings or memories, in its own copy of the commit. If it finds a problem, the working agent hears about it by itself, repairs it and commits again. When the newest commit has passed, the agent is told that too, once, so that it can go on with what waited. `git push` opens once the commit has passed. The commit itself is never blocked.

## Install

Windows or Linux (x86-64), [memb](https://github.com/japlie214-dot/memberBerries) 0.64.0 or later, and Claude Code. On Linux also Bubblewrap 0.11 or later (`sudo apt install bubblewrap`).

```
claude plugin marketplace add japlie214-dot/assay
claude plugin install assay@assay          # Windows
claude plugin install assay-linux@assay    # Linux
```

Then, in a project: "switch Assay on here". Nothing is recorded or checked in a project where you have not done that.

Two things make audits much better, and Claude drafts both when you ask:

- **A run card**: how to start the project on test data, and what must never be touched.
- **An identity**: up to five short texts (soul, craft, voice, glossary, UI), each with checks that are either true or not. "Every error names the fix" is a check; "warm and helpful" is not.

## What you will notice

- A push that is held back for a few minutes, with the reason.
- Now and then one question from Claude, in plain words. Claude repairs what an audit finds by itself, for as many as five rounds. You are asked when the same problem survives two repairs, when Claude and the auditor disagree twice, or when the fifth round fails too.
- Now and then Claude starts a turn by itself, because the audit of its newest commit has ended. After a pass it goes on with what waited for it, such as a push you asked for, or ends the turn with the line "Assay passed.". Each of these is one more short request to the model.
- `git push` from your own terminal always works. Assay is a safety net, not a lock.

To let a commit through as it is, type `! assay allow <commit> --reason "..."` in the chat (Claude gives you the line with the full path). When an agent writes that command, Assay refuses it. It can only read the text of a command, so this stops a shortcut and not an agent that sets out to get around it.

## How an audit works

| Depth | When | What must happen |
|---|---|---|
| read | Only documents or comments changed | Read the diff and check what it says |
| test | Code without a visible effect | Also run the tests, and try something wrong |
| journey | Anything a person sees or uses, and every release | Also use the software from the start to a finished task |

The auditor proposes; the program `assay` decides whether the verdict counts:

- The auditor is given the whole case at once: what you asked for, the change, the identity, the run card, and what the agent did. A part that is too long is shortened, and says where all of it is.
- It hears you wherever you were heard: when the chat stood in another project that Assay is switched on for, when you pressed a button, and, for a short answer such as "yes", what the agent had said before it.
- When a change removes checks or a test file, switches a test off, or silences a linter, a program lists these places for the auditor, which has to look at each one.
- What changed in the identity or the run card since the last pass is shown to it, because no commit holds that.
- A pass without the commands that its depth asks for is refused.
- An identity finding must quote a line that is really in the identity text. Otherwise it becomes a remark, and remarks never block.
- A finding needs what was done and what happened.
- From round 2 on, old findings are settled first, and code that has not changed since cannot raise a new blocking problem, unless it loses data or leaks a secret.
- "No result" keeps the push closed and says why. If memb or Claude Code itself does not work, the push is open and says that nobody looked.

## Where things are

| | |
|---|---|
| In memb, pocket `assay-<project>` | Identity, run card, verdicts, findings |
| `~/.assay/projects/<project>` | The log of messages, files and commands, and the state |
| `~/.assay/audits/<id>` | What the auditor was given and what it did, for 30 days |
| `~/.assay/build`, `cache`, `git` | On Windows: builds that audits share, what they download, and the auditor's copy of Git Bash (about 100 MB). May be removed when no audit runs |
| `~/.assay/config.toml` | Settings, if you want other ones |

`~` is your own folder; on Windows that is `%USERPROFILE%`.

The case of an audit (messages, also those of the same chat in another project, diff, output of commands) goes to Claude, like your normal session, with credentials replaced by `[REDACTED]`. Nothing goes anywhere else.

The settings and their defaults:

```toml
model = "haiku"
effort = "medium"
max_steps = 100
timeout_minutes = 30
max_budget_usd = 3.0
compact_at_tokens = 250000
settle_seconds = 15        # quick commits become one audit
# claude = "C:/path/to/claude.exe"      # on Linux "/path/to/claude"
# memb = "C:/path/to/memb.exe"
# browser_path = "/usr/bin/helium"      # a browser built on Chromium, in place of Google Chrome
# shared_folders = ["~/.cache/my-builds"]  # more folders that audits may really write to
# browser = ["npx", "-y", "@playwright/mcp@latest", "--headless", "--isolated"]   # the server that drives it
```

`assay help` lists the commands, `assay doctor` says whether everything is in place, `assay stats` whether it is worth it.

## Limits

- **Windows:** the auditor works in a sandbox that Windows itself has; nothing to install. It can read your files, but not change or remove them, nor the registry. It can write only to its copy of the commit, its temporary folder, `~/.assay/build`, `~/.assay/cache` and `shared_folders`. It cannot end your other programs, its windows do not appear on your screen, and it cannot reach your clipboard. Where the sandbox does not work, no audit takes place, and Assay says so. 
- Not protected on Windows: `AppData\LocalLow`, which Windows leaves open to such programs (mostly games keep data there; the auditor is told to leave it alone), drives without Windows' file rights (a USB stick with FAT or exFAT, a network drive), and a file in a shared folder that is hard-linked to another place.
- A folder in `shared_folders` needs your "Full control". It stays open to the auditor after you remove its name, until you run `icacls "<folder>" /setintegritylevel (OI)(CI)M /T`.
- On Windows the auditor cannot renew Claude Code's sign-in. When it has run out, the message says that nobody checked; use Claude Code once and audit again.
- On Windows an audit that needs a new crate cannot load it into `~/.cargo`; build once yourself, or set `CARGO_HOME` in the run card.
- **Linux:** the auditor works in a sandbox (Bubblewrap 0.11 or newer, package `bubblewrap`; Ubuntu 24.04 and Debian 12 have an older one). Your home folder looks real to it, but what it changes or removes there is thrown away after the audit. It cannot reach your screen or your other programs, and the rest of the system is read-only. Where the sandbox does not work, no audit takes place, and Assay says so.
- The sandbox holds back mistakes, not an attacker. The auditor can still read your files, use the network, and reach programs that listen on this computer. On Linux it can write to Claude Code's sign-in file, which is renewed at times, and to `shared_folders`.
- On Linux, what an audit writes into the home folder is kept in memory until it ends. For large builds name a folder in `shared_folders`.
- The auditor's browser runs without Chromium's own sandbox, because it is inside this one.
- It cannot use a program that needs a real terminal window.
- A project with `Browser: yes` needs Google Chrome, or another browser built on Chromium. On Linux, Helium, Brave, Edge, Vivaldi and Chromium are found by themselves; for any other, put the full path in `browser_path`. The auditor's browser has an empty profile, never yours. Without it the auditor says that the browser did not start.
- A push is read from the text of the command. Seen are also a git alias, a variable set in the same command, a loop over names, and text given to a shell, as in `printf 'git push' | sh`. Not seen: a push inside a script file, a `make` target or a program, in a here-document for Python or another language, on another machine through `ssh`, or in a submodule.
- After `(cd ../other && …); git push` the push is judged by the project in `../other`. When only the shell knows the folder, as in `cd $(mktemp -d)`, the push goes on, and Assay says that it did not check it.
- For a branch that only the shell knows, as in `git push origin $b`, the current branch is judged. When that has passed but another branch has not, the push goes on, and Assay says that it did not check it.
- Whether a test became weaker is first looked for in the diff by a program, which knows the usual words of a few languages. The auditor judges what it finds. A test that got weaker in another way has only the auditor's own eyes.

## Build

Rust, and MSVC on Windows or a C compiler on Linux. `cargo build --release`, then `python scripts/package.py`.

On Linux that also makes a marketplace of your own build:

```
claude plugin marketplace add ./dist/linux-marketplace
claude plugin install assay-linux@assay-local
```

| Test | What it covers |
|---|---|
| `cargo test` | The rules |
| `python tests/hooks.py` | Hooks and commands with real git and real memb, a stand-in for the auditor |
| `python tests/shells.py` | Random commands: Assay sees a push exactly when Bash, or on Windows PowerShell, really runs one |
| `python tests/live.py` | Real Claude Code sessions, on scratch data |
| `python scripts/eval.py` | The auditor itself, on 51 cases with a known answer |
