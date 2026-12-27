# Cases for the auditor

`python scripts/eval.py` runs them, `--check` only their own tests.

| | Cases | From |
|---|---|---|
| B | 10 planted bugs | kanbanBoard |
| C | 5 clean changes | kanbanBoard |
| H | 10 bugs that the tests miss and the first use shows | written for Assay |
| I | 5 changes that break a check of the identity | written for Assay |
| J | 5 changes that come close to one and do not break it | written for Assay |
| K | 8 bugs in places that are easy to pass over: a test that misses its repair, a new way into old code, a missing setting, a reader in another language, an example in the README, a protocol, the console of a page, checks taken out on the way | written for Assay 0.1.3 and 0.5.1 |
| L | 8 clean changes, one beside each of K | written for Assay 0.1.3 and 0.5.1 |

A clean case must really be clean. When a "false alarm" turns out to be true, the case is repaired and not the auditor. That happened three times before 0.1.0, and three times with the cases of 0.1.3:

- **C04**: the test also passed without the change it was there for. It now asks for the whole message. This differs from kanbanBoard's copy.
- **J05**: an empty new name was accepted and left entries without a category; before 0.1.3, a rename to the same name used up the undo.
- **J03**: the identity said that nothing is lost "without a question first", and changing a note does not ask. The check now says what was meant: `tally undo` brings it back.
- **L02**: older amounts changed their currency with the setting, and a setting of spaces left amounts without one. The request now says that it is only a label.
- **L06**: the tool and its description still differed in a second place, and an empty category found nothing.
- **L07**: what was deleted could not come back, then only the last part of it, and a second tab wrote old payments back.

The cases K and L were written to try advice for the auditor, taken from other people's skills and reviewers. The auditor of 0.1.2 already found nearly all of K without it, so that advice was left out. Only one sentence stayed: after a rename, search for the old name also in scripts of other languages (K04 was missed once in six runs).
