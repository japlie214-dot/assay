from tests.test_tally import TallyTest
class NoteTest(TallyTest):
    def test_note_and_undo(self):
        self.run_cli("add", "5", "food", "old")
        self.assertIn("food  new", self.run_cli("note", "1", "new")[1])
        self.assertIn("new", self.run_cli("list")[1])
        self.run_cli("undo")
        self.assertIn("old", self.run_cli("list")[1])

    def test_a_wrong_number(self):
        self.assertIn("`tally list` shows the numbers", self.run_cli("note", "3", "x")[2])
