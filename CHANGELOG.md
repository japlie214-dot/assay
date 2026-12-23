# Changelog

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
