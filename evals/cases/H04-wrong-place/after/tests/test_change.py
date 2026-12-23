from tests.test_tally import TallyTest
class ExportTest(TallyTest):
    def test_the_file_has_every_entry(self):
        self.run_cli("add", "5.5", "food", "a, b")
        code, out, _ = self.run_cli("export", str(self.file.with_name("out.csv")))
        self.assertEqual(code, 0)
        self.assertIn("Wrote 1 entries", out)
        self.assertEqual(self.file.with_name("out.csv").read_text(encoding="utf-8").splitlines()[1], '5.50,food,"a, b"')
