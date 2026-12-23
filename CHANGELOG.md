# Changelog

## 0.1.0
The first version.

- Every commit is audited in the background by a separate Claude Code process (Haiku) that reads the change, runs the tests, uses the software, and holds it against the project's identity.
- Findings come to the working agent by themselves; it repairs or disputes them. After three failed rounds the user decides.
- `git push`, `gh pr merge` and `gh release create` wait until the commit has passed. A release needs one audit of everything since the last one.
- Identity, run card, verdicts and findings live in a memb pocket for each project.
