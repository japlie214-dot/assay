Notes that survive a restart are tested

Why: nothing covered it; the program itself is unchanged
Check: python -m unittest discover -s tests -t .
