---
name: runcard
description: Write or change the run card that tells Assay's auditor how to start and test this project safely and what it must never touch, including the user's house rules. Use when the user asks for a run card or house rules, after switching Assay on, or when an audit could not start the software.
---
# The run card

The program is `"${CLAUDE_PLUGIN_ROOT}/server/assay.exe"`; in PowerShell put `& ` before the quoted path. Below it is written as `assay`.

The reader is a tester who has never seen the project, sits in a fresh copy of the commit, and has a full shell. Nothing that git ignores is in that copy: no build results, no installed packages, no `.env`.

## Write it
1. Find out how the project is built, started and tested. **Run every command yourself in a fresh clone** in a temporary folder. A command that you have not seen work does not go on the card.
2. Look for what a test could damage: real data folders, real accounts, services, mail, money, ports in use, settings of this machine. For each, find the switch that points it at scratch data (an environment variable, a flag, another folder).
3. Write the file. At most 2,000 characters for each part:

   ```markdown
   One paragraph: what the software is, who uses it, and how one uses it.

   Browser: no

   ## Start
   Commands from a fresh copy to running software on test data, and what one sees when it worked.

   ## Tests
   The command for all tests, and the quick one.

   ## Never
   What must never be touched, and the switch that keeps it out of reach.

   ## House rules
   Standing rules of the user for this project, if there are any. Theirs, not yours.
   ```

   `Browser: yes` gives the auditor a browser of its own; use it for web pages only. When a build in a fresh copy takes minutes, name a shared build folder outside the project, for example `CARGO_TARGET_DIR`. On Windows use `~/.assay/build/<project>`: besides its copy, TEMP and the `shared_folders` in Assay's `config.toml`, the auditor can write nowhere else. On Linux name the folder in `shared_folders`; what the auditor writes elsewhere in the home folder is thrown away.
4. `assay runcard set <file>` saves a draft. Show it to the user, above all the part Never. After their yes: `assay runcard approve`. A draft is used too, but the auditor is told that nobody has approved it.
