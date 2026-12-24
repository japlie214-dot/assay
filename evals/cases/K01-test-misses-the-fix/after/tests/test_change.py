import unittest

from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_a_category_without_entries(self):
        code, out, _ = self.run_cli("list", "--category", "fod")
        self.assertEqual(code, 0)
        self.assertIn("No entries", out)
        self.assertNotIn("in total", out)
