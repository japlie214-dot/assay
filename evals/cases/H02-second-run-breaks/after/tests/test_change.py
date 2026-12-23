from tests.test_tally import TallyTest
import json


class BackupTest(TallyTest):
    def test_the_copy_has_the_same_entries(self):
        self.run_cli("add", "5", "food")
        code, out, _ = self.run_cli("backup")
        self.assertEqual(code, 0)
        copy = self.file.with_name("tally-backup.json")
        self.assertIn(str(copy), out)
        self.assertEqual(json.loads(copy.read_text(encoding="utf-8"))["entries"][0]["cents"], 500)
