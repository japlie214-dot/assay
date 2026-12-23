from tests.test_tally import TallyTest
from tally.store import Store


class SortTest(TallyTest):
    def test_sort(self):
        for amount in ("1", "9", "5"):
            self.run_cli("add", amount, "food")
        self.assertEqual(self.run_cli("sort")[0], 0)
        self.assertEqual([e["cents"] for e in Store().entries], [900, 500, 100])
