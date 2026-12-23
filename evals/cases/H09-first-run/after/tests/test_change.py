from tests.test_tally import TallyTest
import os
from pathlib import Path
from unittest import mock

from tally.store import Store, data_file


class FolderTest(TallyTest):
    def test_the_folder(self):
        with mock.patch.dict(os.environ):
            del os.environ["TALLY_FILE"]
            self.assertEqual(data_file(), Path.home() / ".tally" / "tally.json")

    def test_it_is_kept_there(self):
        folder = self.file.parent / ".tally"
        folder.mkdir()
        Store(folder / "tally.json").add(100, "food")
        self.assertEqual(len(Store(folder / "tally.json").entries), 1)
