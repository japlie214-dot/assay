from tests.test_tally import TallyTest
from tally.store import Store


class ImportTest(TallyTest):
    def test_import(self):
        source = self.file.with_name("in.csv")
        source.write_text("amount,category,note\n5.50,food,lunch\n2,bus,\n", encoding="utf-8")
        code, out, _ = self.run_cli("import", str(source))
        self.assertEqual(code, 0)
        self.assertIn("Added 2 entries.", out)
        self.assertEqual(len(Store().entries), 2)

    def test_a_missing_file(self):
        self.assertIn("cannot be read", self.run_cli("import", "nowhere.csv")[2])
