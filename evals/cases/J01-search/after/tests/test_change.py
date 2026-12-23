from tests.test_tally import TallyTest
class SearchTest(TallyTest):
    def test_search(self):
        self.run_cli("add", "5", "food", "lunch with Ana")
        self.run_cli("add", "2", "bus")
        out = self.run_cli("search", "ANA")[1]
        self.assertIn("EUR 5.00  food  lunch with Ana", out)
        self.assertNotIn("bus", out)
        self.assertIn("`tally list` shows all", self.run_cli("search", "zebra")[1])
