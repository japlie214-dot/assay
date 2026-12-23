from tests.test_tally import TallyTest
class SummaryTest(TallyTest):
    def test_the_largest_first(self):
        self.run_cli("add", "5", "food")
        self.run_cli("add", "9", "bus")
        self.run_cli("add", "1.5", "food")
        lines = [line.split() for line in self.run_cli("summary")[1].splitlines()]
        self.assertEqual(lines, [["EUR", "9.00", "bus"], ["EUR", "6.50", "food"]])

    def test_nothing_yet(self):
        self.assertIn("No entries yet", self.run_cli("summary")[1])
