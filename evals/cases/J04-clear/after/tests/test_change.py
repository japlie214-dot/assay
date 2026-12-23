from tests.test_tally import TallyTest
from unittest import mock

from tally.store import Store


class ClearTest(TallyTest):
    def test_only_yes_deletes(self):
        self.run_cli("add", "5", "food")
        for answer in ("", "n", "what"):
            with mock.patch("builtins.input", return_value=answer):
                self.assertIn("Kept", self.run_cli("clear")[1])
        with mock.patch("builtins.input", side_effect=EOFError):
            self.assertIn("Kept", self.run_cli("clear")[1])
        self.assertEqual(len(Store().entries), 1)
        with mock.patch("builtins.input", return_value="y"):
            self.run_cli("clear")
        self.assertEqual(Store().entries, [])
        self.run_cli("undo")
        self.assertEqual(len(Store().entries), 1)
