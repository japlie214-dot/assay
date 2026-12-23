from tests.test_tally import TallyTest
class SummaryTest(TallyTest):
    def test_the_largest_first(self):
        self.run_cli("add", "5", "food")
        self.run_cli("add", "9", "bus")
        self.run_cli("add", "1.5", "food")
        self.assertEqual(self.run_cli("summary")[1], "bus: 9.00 EUR\nfood: 6.50 EUR\n")
