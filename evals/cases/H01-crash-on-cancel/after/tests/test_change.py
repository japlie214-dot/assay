from tests.test_tally import TallyTest
from unittest import mock


class AskTest(TallyTest):
    def test_asks_for_what_is_missing(self):
        with mock.patch("builtins.input", side_effect=["4.20", "coffee"]):
            code, out, _ = self.run_cli("add")
        self.assertEqual(code, 0)
        self.assertIn("Added EUR 4.20 for coffee.", out)
