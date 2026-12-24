import unittest

from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_a_category_without_entries(self):
        self.run_cli("add", "3", "bus")
        code, out, _ = self.run_cli("list", "--category", "fod")
        self.assertEqual(code, 0)
        self.assertEqual(out, "No entries for fod. `tally list` shows all of them.\n")

    def test_an_empty_notebook(self):
        self.assertIn("No entries yet", self.run_cli("list", "--category", "fod")[1])
