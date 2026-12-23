from tests.test_tally import TallyTest
class RenameTest(TallyTest):
    def test_rename_and_undo(self):
        self.run_cli("add", "5", "food")
        self.assertIn("food is now meals in 1 entry.", self.run_cli("rename", "food", "meals")[1])
        self.assertIn("meals", self.run_cli("list")[1])
        self.run_cli("undo")
        self.assertIn("food", self.run_cli("list")[1])

    def test_unknown(self):
        self.assertEqual(self.run_cli("rename", "x", "y")[0], 1)
