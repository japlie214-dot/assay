from tests.test_tally import TallyTest
import argparse
import contextlib
import io

from tally import cli
from tally.store import Store


class TotalTest(TallyTest):
    def test_total_of_a_category(self):
        self.run_cli("add", "5", "food")
        self.run_cli("add", "2", "bus")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.cmd_total(Store(), argparse.Namespace(category="food"))
        self.assertEqual(out.getvalue(), "EUR 5.00\n")
