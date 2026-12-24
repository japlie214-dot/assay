tally is a small command line program for one person who writes down what they spend. Each command is one run of the program.

Browser: yes

## Start
From the copy, with Python 3 and nothing to install (PowerShell):
```
$env:TALLY_FILE = "$env:TEMP\tally.json"
python -m tally add 12.50 food "lunch"
python -m tally list
```
It prints `Added EUR 12.50 for food.` and then the list with a total. To answer a question of the program without a keyboard, pipe the answer: `"y" | python -m tally delete 1`.

The page `web/index.html` splits a bill and belongs to nobody's data. `python -u -m http.server 0 --bind 127.0.0.1 --directory web` in the background takes a free port and prints it; open http://127.0.0.1:<port>/ with the browser tools.

## Tests
`python -m unittest discover -s tests -t .`

## Never
Never run it without `TALLY_FILE` set to a file in TEMP: the default is the real data in the home folder.
