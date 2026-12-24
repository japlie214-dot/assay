from tally import server
from tally.store import Store
from tests.test_tally import TallyTest


class ServerTest(TallyTest):
    def setUp(self):
        super().setUp()
        Store().add(280, "coffee")
        Store().add(350, "bus")

    def test_all(self):
        text = server.call("list_entries", {})
        self.assertIn("coffee", text)
        self.assertTrue(text.endswith("EUR 6.30 in total"))

    def test_one_category(self):
        text = server.call("list_entries", {"category": "bus"})
        self.assertNotIn("coffee", text)
        self.assertTrue(text.endswith("EUR 3.50 in total"))
        self.assertEqual(server.call("list_entries", {"category": "tea"}), "There are no entries for tea.")
