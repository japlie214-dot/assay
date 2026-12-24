import unittest

from tally.store import Store
from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_a_note_is_still_there_next_time(self):
        self.run_cli("add", "12.50", "food", "Käse & Brot")
        self.assertEqual(Store().entries, [{"cents": 1250, "category": "food", "note": "Käse & Brot"}])
        self.assertIn("EUR 12.50  food  Käse & Brot", self.run_cli("list")[1])
