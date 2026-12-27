---
name: audit
description: Work with Assay's audits of this project. Use when the user asks to switch Assay on or off, to check or audit a commit now, before a release, when `git push` is held back by Assay, to see or dispute findings, or to see what audits found and cost.
---
# Assay's audits

The program is `"${CLAUDE_PLUGIN_ROOT}/server/assay.exe"`; in PowerShell put `& ` before the quoted path. Below it is written as `assay`. Run it inside the project.

Audits start by themselves after each commit, and the result of the newest one comes to you by itself, a pass too. Most of the time there is nothing to do here.

| The user wants | Run |
|---|---|
| Assay for this project | `assay init`, then offer to draft a run card and an identity (skills `runcard` and `identity`) |
| To know where things stand | `assay status` |
| A commit checked now | `assay audit` in the background; `--deep` when it should be used as a person would |
| A release | `assay audit --release` in the background, before tagging or `gh release create` |
| What was found | `assay findings`, or `--all` |
| Whether it is worth it | `assay stats` |
| It does not work | `assay doctor` |
| It gone from this project | `assay off` |

## A finding comes in
1. Repeat what it says under "Seen" before you change anything. An auditor can be wrong.
2. It is right: repair the cause, add the test that would have caught it, commit. The new commit is checked by itself.
3. It is wrong: leave the code alone. Write `Dispute F2: <reason, with evidence>` in the commit message; `git commit --allow-empty` is fine. The auditor rules on it.
4. A repair that did not work: do not patch it again. Find out why, and consider another way.
5. A repair would change what the user asked for: ask them first.

A failed round is no reason to ask; the next one runs by itself. Assay stops only when going on alone leads nowhere: two repairs of the same problem did not hold, two disputes were upheld, or five rounds failed. Then repair nothing. Ask the user one question about what a person using the software would notice, without files, functions or finding numbers, with the choices and your recommendation.

## A push is held back
Do not retry it and do not look for another way to push. If an audit is running, do other work or end your turn: the result wakes you. If the message names a command, run it in the background.

Letting a commit through without a pass (`assay allow`) is the user's decision, and only they can run it: here in the chat with `! ` in front, or in a terminal. Give them the whole line with the full path and a reason, and say what is still open.

## The same mistake again
`assay stats` lists what was found three times or more. Offer the user to keep it as a lesson in memb, in one sentence, and save it only if they say yes.
