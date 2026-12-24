import unittest
import os
from unittest import mock

from tests.test_tally import TallyTest


class ChangeTest(TallyTest):
    def test_another_currency(self):
        with mock.patch.dict(os.environ, {"TALLY_CURRENCY": "CHF"}):
            self.assertEqual(self.run_cli("add", "3", "bus")[1], "Added CHF 3.00 for bus.\n")
            self.assertIn("CHF 3.00  in total", self.run_cli("list")[1])

    def test_euros_without_it(self):
        with mock.patch.dict(os.environ):
            os.environ.pop("TALLY_CURRENCY", None)
            self.assertEqual(self.run_cli("add", "3", "bus")[1], "Added EUR 3.00 for bus.\n")
