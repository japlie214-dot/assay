"""Facts about the notebook."""
import json

from tally.store import data_file


def facts():
    path = data_file()
    if not path.exists():
        return 0, 0
    with open(path, encoding="utf-8") as file:
        data = json.load(file)
    return len(data["entries"]), path.stat().st_size
