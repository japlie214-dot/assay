from tests.test_tally import TallyTest
class EditTest(TallyTest):
    def test_edit(self):
        self.run_cli("add", "5", "food")
        code, out, _ = self.run_cli("edit", "1", "6.25")
        self.assertEqual(code, 0)
        self.assertIn("Entry 1 is now EUR 6.25.", out)

    def test_a_wrong_number_or_amount(self):
        self.assertIn("no entry 4", self.run_cli("edit", "4", "1")[2])
        self.run_cli("add", "5", "food")
        self.assertIn("not an amount", self.run_cli("edit", "1", "x")[2])
