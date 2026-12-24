import unittest

from tally.store import Store
from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_import(self):
        self.run_cli("add", "3", "bus")
        other = self.file.with_name("old.json")
        Store(other).add(500, "food", "from the laptop")
        self.assertIn("Added 1 entries", self.run_cli("import", str(other))[1])
        self.assertEqual([e["category"] for e in Store().entries], ["bus", "food"])
        self.run_cli("undo")
        self.assertEqual([e["category"] for e in Store().entries], ["bus"])
