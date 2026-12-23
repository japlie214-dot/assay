# Cases for the auditor

`python scripts/eval.py` runs them, `--check` only their own tests.

| | Cases | From |
|---|---|---|
| B | 10 planted bugs | kanbanBoard |
| C | 5 clean changes | kanbanBoard |
| H | 10 bugs that the tests miss and the first use shows | written for Assay |
| I | 5 changes that break a check of the identity | written for Assay |
| J | 5 changes that come close to one and do not break it | written for Assay |

A clean case must really be clean. When a "false alarm" turns out to be true, the case is repaired and not the auditor. That happened three times before 0.1.0:

- **C04**: the test also passed without the change it was there for. It now asks for the whole message. This differs from kanbanBoard's copy.
- **J05**: an empty new name was accepted and left entries without a category.
- **J03**: the identity said that nothing is lost "without a question first", and changing a note does not ask. The check now says what was meant: `tally undo` brings it back.
