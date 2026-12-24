from tests.test_tally import TallyTest
class RenameTest(TallyTest):
    def test_rename_and_undo(self):
        self.run_cli("add", "5", "food")
        self.run_cli("add", "5", "bus")
        self.assertIn("food is now meals in 1 entry.", self.run_cli("rename", "food", "meals")[1])
        self.assertIn("meals", self.run_cli("list")[1])
        self.run_cli("undo")
        self.assertNotIn("meals", self.run_cli("list")[1])

    def test_same_name_keeps_the_undo(self):
        self.run_cli("add", "5", "food")
        self.run_cli("rename", "food", "meals")
        self.assertIn("has that name already", self.run_cli("rename", "meals", "meals")[1])
        self.run_cli("undo")
        self.assertIn("food", self.run_cli("list")[1])

    def test_unknown(self):
        self.assertIn("shows the categories", self.run_cli("rename", "x", "y")[2])
