from tests.test_tally import TallyTest
class InfoTest(TallyTest):
    def test_info(self):
        self.assertIn("0 entries, 0 bytes", self.run_cli("info")[1])
        self.run_cli("add", "5", "food")
        self.assertIn(f"1 entry, {self.file.stat().st_size} bytes", self.run_cli("info")[1])
