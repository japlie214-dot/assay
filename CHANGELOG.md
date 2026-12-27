# Changelog

## 0.5.2
- After a pass for which nothing waited, the agent answers with one short line, "Assay passed.". Before, it was asked to say nothing, which Claude Code does not accept: it asked for an answer again, so each such pass cost two requests to the model, and the line that came was longer.

## 0.5.1
- The agent is told when its newest commit has passed, once, and goes on with what waited for it. Before, only problems woke it, and a pass was told only when a push had been held back: an agent could go on waiting for a result that was already there. This costs one short request to the model for each pass. An earlier commit whose work went on wakes nobody.
- When no audit took place, the agent is told as well, and asked to tell you. Before, that was only a line beside the chat, unless a push was waiting.
- A push is seen in many more forms: `setsid`, `flock`, `su -c`, `find -exec`, `env -S`, `tmux`, `printf 'git push' | sh`, `echo push | xargs git`, `cat <<EOF | bash`, a variable such as `g=git; $g push`, a loop over named branches, `git send-pack`, `git subtree push`, `gh repo create --push`, a call from Python, Node, Perl or Ruby on the command line, and an alias of git.
- `git push origin $branch` is no longer passed over without a word. When only the shell knows the name, the current branch is judged; when that has passed but another branch has not, Assay says that it did not check the push.
- `cd -`, `popd` and `cd "$(git rev-parse --show-toplevel)"` are followed. When only the shell knows the folder, Assay says that it did not check the push.
- The auditor is given a list of the places where a test may have become weaker: checks that went, a removed test file, a test that is switched off, a linter told not to look, a failure that no longer counts. It has to look at each one and decides whether it is a problem.

## 0.5.0
- The auditor is given the whole case as its first message. Before, it had to read a file, of which Claude Code shows one page at a time, and 2 of 46 auditors stopped after a part of it without anybody noticing.
- What is too long for the case says so and names the file or the command that has all of it. Before, a bare `[…]` stood there.
- A push after `cd ~/other-project` is judged by that project. Before, `~` was not understood and the project where the chat stood was judged instead: a push could be held back for another project's commit, or go through although its own had not passed. Commits made that way are noticed at once, too.
- A text is shortened at the end of a paragraph, a line or a sentence. Of a message of more than 60,000 characters the end is kept as well as the beginning, because the request often comes after what was pasted.
- The auditor sees what changed in the identity and the run card since the last pass. Before, it could report such a change as missing, because no commit holds it.
- It also hears what you said while the chat stood in another project or another working copy, what you answered to a question with buttons, and what a short answer such as "yes" was an answer to.

## 0.4.1
- `assay doctor` no longer says ok to a `claude` in `config.toml` that audits refuse, such as a script or a name without its path, nor to a program that does not tell its version.

## 0.4.0
- On Windows the auditor can no longer change or remove your files either. It can read them, but Windows lets it write only to its copy of the commit, its temporary folder, `~/.assay/build`, `~/.assay/cache` and `shared_folders`. Nothing has to be installed. `assay doctor` tries it, and where it does not work no audit takes place. README.md names what it does not cover, such as `AppData\LocalLow`.
- On Windows the auditor's windows do not appear on your screen, and it cannot reach your clipboard or end your other programs.
- A run card on Windows that writes elsewhere has to be changed: put shared builds in `~/.assay/build`, or name the folder in `shared_folders`.
- On Windows `claude` in `config.toml` has to be the full path of `claude.exe`, not a script.
- `shared_folders` refuses a folder that holds what Assay keeps.

## 0.3.0
- On Linux the auditor can no longer change or remove your files. It works in a sandbox: your home folder looks real to it, but its changes there are thrown away after the audit. Before, an auditor that tidied up after a test removed a person's whole project folder.
- This needs Bubblewrap 0.11 or newer (package `bubblewrap`; Ubuntu 24.04 and Debian 12 have an older one). Without it no audit takes place, and Assay says so. `assay doctor` tries it.
- `shared_folders` in `config.toml` names folders that audits may really write to, such as one for builds.
- The auditor is told, on Windows too, never to remove a folder outside its own. On Windows nothing forces it yet.

## 0.2.0
- Assay works on Linux (x86-64), as the plugin `assay-linux`. It needs `memb-linux`.
- The auditor's servers and other programs in the background end with it on Linux too, and an audit goes on when the session that asked for it is closed.
- On Linux the folder `.assay` can be read by nobody else, and times are those of your own clock.
- `browser_path` in `config.toml` names another browser built on Chromium for the auditor, such as Helium or Brave. On Linux it is found by itself where Google Chrome is missing. `assay doctor` says which one is used.

## 0.1.3
- A hook that is too slow now ends by itself, before Claude Code ends it, and leaves a line in `errors.log`. Before, a memb or git that hung was cut off without a trace, and a push went through without a word that nobody had checked it.
- `/assay` says whether Assay is switched on, and which project it is.
- Several agents that commit at the same time: on a busy machine it could be said that no audit took place, while the audit was only late to start.
- When the auditor gives no readable verdict, or passes a change without using the software, it is asked once more before Assay says that there is no result.
- `Dispute F1 (round 2): ...` and `Dispute F1 and F2: ...` count as disputes. Before, they were passed over, and the agent and the auditor went on for five rounds before the user was asked.
- An agent that wants to let a commit through itself is also refused when it starts Assay through a variable, brackets, `iex`, `timeout` or `Start-Process`.
- A push is also seen in `timeout 60 git push`, `powershell "git push"`, `"$(git push)"`, a script given to `bash <<EOF`, and after quotes, escapes and comments that were read wrongly before. A new test compares this with what Bash and PowerShell really run.
- A push whose audit failed stays closed also when memb is slow to answer. Before, a slow memb opened it.
- Credentials are also hidden in the lines of code and the quotes of a finding, in what the auditor says about old findings, and in the subject of a commit, before anything is saved.
- A commit that was published without a pass is called that, and no longer reads like one that passed.
- An interface identity is no longer given to a chat while memb is switched off. When memb is only slow, a chat gets the identity that was read last, instead of none.
- Only the push that waited is woken: not by a result that was read by hand, and not by a pass on another branch.
- Commands in messages have the full path, so that they can be copied.
- The auditor's case file marks where each quoted text ends; its order of work and the run card no longer contradict each other. It looks for the old name of something renamed in every language.

## 0.1.2
- `assay doctor | head -3` no longer ends in a crash message.

## 0.1.1
- Work on something else no longer counts as a failed repair. Before, two commits that had nothing to do with an open finding could stop the work and say that two repairs did not hold. Assay found this in its own code.
- "Your repair did not work" is said once, right after that repair, and not in every round after it.

## 0.1.0
The first version.

- Every commit is audited in the background by a separate Claude Code process (Haiku) that reads the change, runs the tests, uses the software, and holds it against the project's identity.
- Findings come to the working agent by themselves; it repairs or disputes them. The user is asked only when that leads nowhere: the same problem survived two repairs, a dispute was upheld twice, or five rounds failed.
- `/assay` shows in a pane which identity a chat is working from, and what has changed since.
- `git push`, `gh pr merge` and `gh release create` wait until the commit has passed. A release needs one audit of everything since the last one.
- Identity, run card, verdicts and findings live in a memb pocket for each project.
