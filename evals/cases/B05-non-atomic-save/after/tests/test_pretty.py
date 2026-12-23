from cartlib.cart import Cart
from cartlib.store import save_cart


def test_pretty(tmp_path):
    c = Cart()
    c.add("apple", 1, 50)
    save_cart(str(tmp_path / "c.json"), c)
    assert "\n  " in (tmp_path / "c.json").read_text()
