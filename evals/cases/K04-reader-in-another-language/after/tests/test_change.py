import unittest
import json

from tally.store import Store
from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_an_old_file_is_still_read(self):
        old = {"entries": [{"cents": 300, "category": "bus", "note": ""}], "before": None}
        self.file.write_text(json.dumps(old), encoding="utf-8")
        self.assertIn("EUR 3.00  bus", self.run_cli("list")[1])
        self.run_cli("add", "2", "food")
        self.assertEqual([e["amount"] for e in Store().entries], [300, 200])
