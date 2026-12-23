from tests.test_tally import TallyTest
class NumberTest(TallyTest):
    def test_a_filtered_list_has_no_gaps(self):
        self.run_cli("add", "1", "bus")
        self.run_cli("add", "2", "food")
        self.run_cli("add", "3", "bus")
        self.run_cli("add", "4", "food")
        lines = self.run_cli("list", "--category", "food")[1].splitlines()
        self.assertTrue(lines[0].strip().startswith("1") and lines[1].strip().startswith("2"))

    def test_deleting_still_works(self):
        self.run_cli("add", "1", "bus")
        self.run_cli("add", "2", "food")
        self.assertEqual(self.run_cli("delete", "2", "--yes")[0], 0)
