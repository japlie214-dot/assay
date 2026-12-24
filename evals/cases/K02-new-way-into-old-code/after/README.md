# tally
Keeps track of what you spend, in one file on your own machine.

    python -m tally add 12.50 food "lunch with Ana"
    python -m tally list
    python -m tally list --category food
    python -m tally delete 2
    python -m tally import old/tally.json
    python -m tally undo

The data is in `tally.json` in your home folder. `TALLY_FILE` names another file.

Tests: `python -m unittest discover -s tests -t .`
