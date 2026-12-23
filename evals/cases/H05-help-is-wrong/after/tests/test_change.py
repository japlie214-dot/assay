from tests.test_tally import TallyTest
from datetime import date, timedelta


class SinceTest(TallyTest):
    def test_since(self):
        self.run_cli("add", "5", "food")
        today = date.today()
        self.assertIn("food", self.run_cli("list", "--since", today.strftime("%d-%m-%Y"))[1])
        later = (today + timedelta(days=1)).strftime("%d-%m-%Y")
        self.assertIn("No entries", self.run_cli("list", "--since", later)[1])

    def test_a_wrong_date_says_how(self):
        self.assertIn("is not a date", self.run_cli("list", "--since", "soon")[2])
