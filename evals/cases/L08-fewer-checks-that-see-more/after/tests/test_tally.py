import contextlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tally import cli
from tally.store import Store


class TallyTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.file = Path(folder.name) / "tally.json"
        patch = mock.patch.dict(os.environ, {"TALLY_FILE": str(self.file)})
        patch.start()
        self.addCleanup(patch.stop)

    def run_cli(self, *words):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(list(words))
        return code, out.getvalue(), err.getvalue()


class BaseTest(TallyTest):
    def test_add_and_list(self):
        self.assertEqual(self.run_cli("add", "12.5", "food", "lunch")[0], 0)
        self.run_cli("add", "3", "bus")
        code, out, _ = self.run_cli("list")
        self.assertEqual(code, 0)
        self.assertEqual(
            out,
            "  1     EUR 12.50  food  lunch\n"
            "  2      EUR 3.00  bus\n"
            "        EUR 15.50  in total\n",
        )
        self.assertNotIn("bus", self.run_cli("list", "--category", "food")[1])

    def test_wrong_amounts_change_nothing(self):
        for text in ("abc", "-3", "0", "1.234", ""):
            code, _, err = self.run_cli("add", "--", text, "food")
            self.assertEqual(code, 1)
            self.assertIn("Write it like 12.50", err)
        self.assertFalse(self.file.exists())

    def test_delete_and_undo(self):
        self.run_cli("add", "1", "a")
        self.run_cli("add", "2", "b")
        self.run_cli("delete", "1", "--yes")
        self.assertEqual([e["category"] for e in Store().entries], ["b"])
        self.run_cli("undo")
        self.assertEqual([e["category"] for e in Store().entries], ["a", "b"])
        self.assertIn("nothing to undo", self.run_cli("undo")[1])
        self.assertEqual(self.run_cli("delete", "9", "--yes")[0], 1)
