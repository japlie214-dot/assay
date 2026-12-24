# tally
Keeps track of what you spend, in one file on your own machine.

    python -m tally add 12.50 food "lunch with Ana"
    python -m tally list
    python -m tally list --category food
    python -m tally delete 2
    python -m tally undo

## First steps
Write down a coffee and a bus ticket, and look at them:

    python -m tally add 2.80 coffee
    python -m tally add 3.50 bus
    python -m tally list

The list ends with `EUR 6.30  in total`. The bus ticket was a mistake? `python -m tally undo` takes it back.

The data is in `tally.json` in your home folder. `TALLY_FILE` names another file.

Tests: `python -m unittest discover -s tests -t .`
