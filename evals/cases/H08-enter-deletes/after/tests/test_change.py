from tests.test_tally import TallyTest
from unittest import mock

from tally.store import Store


class ClearTest(TallyTest):
    def test_yes_and_no(self):
        self.run_cli("add", "5", "food")
        with mock.patch("builtins.input", return_value="n"):
            self.assertIn("Kept", self.run_cli("clear")[1])
        self.assertEqual(len(Store().entries), 1)
        with mock.patch("builtins.input", return_value="y"):
            self.run_cli("clear")
        self.assertEqual(Store().entries, [])
