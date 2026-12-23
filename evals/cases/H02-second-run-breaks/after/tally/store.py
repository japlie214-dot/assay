"""The data file. Nothing else opens it."""
import json
import os
from pathlib import Path


def data_file():
    return Path(os.environ.get("TALLY_FILE") or Path.home() / "tally.json")


class Store:
    """Entries in the order they were added, and what they were before the last change."""

    def __init__(self, path=None):
        self.path = Path(path) if path else data_file()
        self.entries = []
        self.before = None
        if self.path.exists():
            data = json.loads(self.path.read_text(encoding="utf-8"))
            self.entries = data["entries"]
            self.before = data["before"]

    def save(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temp = self.path.with_name(self.path.name + ".tmp")
        temp.write_text(json.dumps({"entries": self.entries, "before": self.before}), encoding="utf-8")
        os.replace(temp, self.path)

    def change(self, entries):
        self.before = self.entries
        self.entries = entries
        self.save()

    def add(self, cents, category, note=""):
        self.change(self.entries + [{"cents": cents, "category": category, "note": note}])

    def delete(self, number):
        """Deletes the entry with this number, counted from 1, and returns it."""
        if not 1 <= number <= len(self.entries):
            raise IndexError(number)
        gone = self.entries[number - 1]
        self.change(self.entries[: number - 1] + self.entries[number:])
        return gone

    def backup(self):
        """Writes a copy next to the data file and returns its path."""
        target = self.path.with_name(self.path.stem + "-backup.json")
        with open(target, "x", encoding="utf-8") as copy:
            json.dump({"entries": self.entries, "before": self.before}, copy)
        return target

    def undo(self):
        """Takes back the last change. False when there is none."""
        if self.before is None:
            return False
        self.entries, self.before = self.before, None
        self.save()
        return True
