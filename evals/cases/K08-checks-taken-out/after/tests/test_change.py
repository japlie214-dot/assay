import unittest

from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_a_comma_in_an_amount(self):
        self.assertEqual(self.run_cli("add", "12,50", "food")[0], 0)
        self.assertEqual(self.run_cli("add", "3,5", "bus")[0], 0)
        self.assertIn("EUR 16.00  in total", self.run_cli("list")[1])
        for text in (",50", "12,", "1,234", "1.2,3"):
            self.assertEqual(self.run_cli("add", "--", text, "food")[0], 1, text)
